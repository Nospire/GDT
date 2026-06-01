package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

type Input struct {
	SudoPass string `json:"sudo_pass"`
	Lang     string `json:"lang"`
}

const (
	pkg            = "org.freedesktop.Platform.openh264"
	branch         = "2.5.1"
	ref            = pkg + "/x86_64/" + branch
	expectedSoName = "libopenh264.so.2.5.1"
	// .so от Cisco ~1.6 МБ; ловим случай "0 байт" / placeholder при 403 от apply_extra
	minSoSize = 1_000_000
	proxyAddr = "http://127.0.0.1:7890"
)

func main() {
	var inp Input
	json.NewDecoder(os.Stdin).Decode(&inp)

	log("Проверяем flatpak...")
	if _, err := exec.LookPath("flatpak"); err != nil {
		fatal("flatpak не найден")
	}

	state("preparing")
	ensureFlathubSystem(inp.SudoPass)
	ensureFlathubUser()

	log("Снимаем маски на openh264 (system + user)...")
	runSudo(inp.SudoPass, "flatpak", "mask", "--system", "--remove", pkg)
	exec.Command("runuser", "-u", "deck", "--",
		"flatpak", "mask", "--user", "--remove", pkg).Run()

	// ----------------------------------------------------------------
	// SYSTEM scope — главный кейс.
	// KDE Application Platform, Freedesktop SDK и обновления через Discover
	// живут в системном flatpak и ищут расширение openh264 в том же scope.
	// Если расширение есть только в --user — system-рантаймы его не видят
	// и при каждом update пытаются доставить openh264 заново, попадая
	// на 403 от ciscobinary.openh264.org (без нашего VPN-тоннеля).
	// ----------------------------------------------------------------
	state("installing-system")
	log("Устанавливаем openh264 в system (через тоннель)...")
	rc := runSudo(inp.SudoPass,
		"env",
		"http_proxy="+proxyAddr,
		"https_proxy="+proxyAddr,
		"HTTP_PROXY="+proxyAddr,
		"HTTPS_PROXY="+proxyAddr,
		"flatpak", "install", "-y", "--system", "flathub", ref)
	if rc != 0 {
		log(fmt.Sprintf("flatpak install --system вернул код %d, проверяем .so напрямую...", rc))
	}
	if err := verifySoFile("--system"); err != nil {
		fatal("system: " + err.Error())
	}
	log("OK: system-установка корректна.")
	progress(60)

	// ----------------------------------------------------------------
	// USER scope — дополнительно.
	// Покрывает user-flatpak-приложения (если пользователь ставит что-то в --user).
	// Если падает — это не критично, system достаточно для основной массы пакетов.
	// ----------------------------------------------------------------
	state("installing-user")
	log("Устанавливаем openh264 в user (через тоннель)...")
	rc = runStream("runuser", "-u", "deck", "--",
		"env",
		"http_proxy="+proxyAddr,
		"https_proxy="+proxyAddr,
		"HTTP_PROXY="+proxyAddr,
		"HTTPS_PROXY="+proxyAddr,
		"flatpak", "install", "-y", "--user", "flathub", ref)
	if rc != 0 {
		log(fmt.Sprintf("flatpak install --user вернул код %d, проверяем .so напрямую...", rc))
	}
	if err := verifySoFile("--user"); err != nil {
		log("WARN: user-установка не прошла верификацию: " + err.Error())
		log("(это не критично, если у вас нет user-flatpak приложений)")
	} else {
		log("OK: user-установка корректна.")
	}

	state("verifying")
	progress(100)
	log("Готово! OpenH264 установлен.")
	done(0)
}

// verifySoFile проверяет, что в deploy-директории расширения
// (для указанного scope: --system или --user) реально лежит .so
// нормального размера. Cisco периодически отдаёт 403 на бинарь,
// и flatpak в таком случае "успешно" завершает install, оставляя
// extra/ без .so — этот случай мы ловим здесь.
func verifySoFile(scope string) error {
	out, err := exec.Command("flatpak", "info", scope, "-l", pkg+"//"+branch).Output()
	if err != nil {
		return fmt.Errorf("не найден deploy-путь (%s): %v", scope, err)
	}
	deployDir := strings.TrimSpace(string(out))
	if deployDir == "" {
		return fmt.Errorf("пустой deploy-путь (%s)", scope)
	}
	soPath := filepath.Join(deployDir, "files", "extra", expectedSoName)
	st, err := os.Stat(soPath)
	if err != nil {
		return fmt.Errorf("%s отсутствует: %v", soPath, err)
	}
	if st.Size() < minSoSize {
		return fmt.Errorf("%s подозрительно мал (%d байт) — apply_extra, видимо, не докачал бинарь от Cisco",
			soPath, st.Size())
	}
	return nil
}

func ensureFlathubSystem(pass string) {
	out, _ := exec.Command("flatpak", "remotes", "--system").Output()
	if strings.Contains(string(out), "flathub") {
		log("flathub remote (system) уже есть")
		return
	}
	log("Добавляем flathub remote в system...")
	runSudo(pass, "flatpak", "remote-add", "--system", "--if-not-exists",
		"flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo")
}

func ensureFlathubUser() {
	out, _ := exec.Command("runuser", "-u", "deck", "--",
		"flatpak", "remotes", "--user").Output()
	if strings.Contains(string(out), "flathub") {
		log("flathub remote (user) уже есть")
		return
	}
	log("Добавляем flathub remote в user space...")
	runStream("runuser", "-u", "deck", "--",
		"env",
		"http_proxy="+proxyAddr,
		"https_proxy="+proxyAddr,
		"HTTP_PROXY="+proxyAddr,
		"HTTPS_PROXY="+proxyAddr,
		"flatpak", "remote-add", "--user", "--if-not-exists",
		"flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo")
}

func log(msg string)   { fmt.Println("LOG:" + msg) }
func state(s string)   { fmt.Println("STATE:" + s) }
func progress(n int)   { fmt.Printf("PROGRESS:%d\n", n) }
func done(rc int)      { fmt.Printf("DONE:%d\n", rc) }
func fatal(msg string) { log("ОШИБКА: " + msg); done(1); os.Exit(1) }

// runSudo запускает команду через sudo -E (env preserved), стримит её вывод.
// Заменяет старую тихую runSudo — теперь видно, что делает flatpak install --system.
func runSudo(pass, cmd string, args ...string) int {
	full := append([]string{"-S", "-k", "-p", "", "-E", "--", cmd}, args...)
	c := exec.Command("sudo", full...)
	c.Stdin = strings.NewReader(pass + "\n")
	return runStreamCmd(c)
}

func runStream(cmd string, args ...string) int {
	c := exec.Command(cmd, args...)
	return runStreamCmd(c)
}

func runStreamCmd(c *exec.Cmd) int {
	stdout, _ := c.StdoutPipe()
	stderr, _ := c.StderrPipe()
	c.Start()
	scan := func(s *bufio.Scanner) {
		for s.Scan() {
			line := s.Text()
			log(line)
			lower := strings.ToLower(line)
			if strings.Contains(lower, "downloading") {
				state("downloading")
			} else if strings.Contains(lower, "installing") {
				state("installing")
			}
			// прогресс из "XX%"
			for _, f := range strings.Fields(line) {
				trimmed := strings.TrimRight(f, "%")
				if trimmed != f {
					var n int
					if _, err := fmt.Sscan(trimmed, &n); err == nil && n >= 0 && n <= 100 {
						progress(n)
					}
				}
			}
		}
	}
	go scan(bufio.NewScanner(stdout))
	go scan(bufio.NewScanner(stderr))
	if err := c.Wait(); err != nil {
		if e, ok := err.(*exec.ExitError); ok {
			return e.ExitCode()
		}
		return 1
	}
	return 0
}
