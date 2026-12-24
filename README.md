# Geekcom Deck Tools

[English version](README.en.md)

![Окно GDT](docs/preview.png)

Обновляет Steam Deck, когда серверы Valve и Flathub недоступны: открывает временный
туннель, ставит обновление и закрывает туннель за собой.

[![Новости](https://img.shields.io/badge/Telegram-Новости-2CA5E0?style=flat&logo=telegram&logoColor=white)](https://t.me/geekcomdeck_news)
[![Чат](https://img.shields.io/badge/Telegram-Чат-2CA5E0?style=flat&logo=telegram&logoColor=white)](https://t.me/Geekcom_hub)
[![Boosty](https://img.shields.io/badge/Boosty-Поддержать-FF6A00?style=flat&logoColor=white)](https://boosty.to/steamdecks)

## Что умеет

- **SteamOS**: проверить и поставить обновление системы.
- **Приложения Flatpak**: обновить всё, что установлено из Discover.
- **Видеокодек OpenH264**: исправить ошибку 403 при обновлении приложений.

## Установка и обновление

В режиме рабочего стола откройте Konsole и выполните:

```bash
curl -fsSL https://gdt.geekcom.org/gdt | bash
```

На рабочем столе появится ярлык. Та же команда обновляет GDT и чинит его, если он не запускается.

## Пароль

Нужен только для обновления SteamOS. GDT держит его в памяти, пока открыто окно, и никуда
не записывает. Если пароля на Steam Deck ещё нет, GDT предложит его создать.

## Если что-то пошло не так

Нажмите «Подробности», потом «Скопировать» и пришлите текст в [чат](https://t.me/Geekcom_hub).
Последний лог лежит и в файле `~/.config/gdt/last.log`.

## Удаление

```bash
rm -rf ~/.scripts/geekcom-deck-tools ~/.config/gdt
rm -f ~/.local/share/applications/gdt.desktop ~/Desktop/gdt.desktop
```

## Сборка

`./package.sh` собирает файлы выпуска в `dist/`, `cargo test` запускает проверки,
`cargo run --example mockup -- ПАПКА` снимает все состояния окна.

Интерфейс сделан на [Slint](https://slint.dev), туннель открывает
[sing-box](https://github.com/SagerNet/sing-box) (GPL-3.0, без изменений), шрифт
[Nunito](ui/OFL.txt) (OFL).
