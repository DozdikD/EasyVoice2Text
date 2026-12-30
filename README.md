<a id="russian"></a>

<div align="center">

[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-1f6feb?style=for-the-badge&logo=googletranslate&logoColor=white)](#russian)
[![English](https://img.shields.io/badge/English-1f6feb?style=for-the-badge&logo=googletranslate&logoColor=white)](#english)

# 🎙️ EasyVoice2Text

**Голосовая диктовка для Windows и OpenCode TUI**

Нажал хоткей, кликнул по виджету — или просто заговорил → текст сам вставляется в активное окно.
Всё локально: [tinyasr](https://github.com/dkaraush/tinyasr), без облака и без сетевых задержек.

[![Release](https://img.shields.io/github/v/release/DozdikD/EasyVoice2Text?style=for-the-badge&color=1f6feb)](https://github.com/DozdikD/EasyVoice2Text/releases)
[![Скачать](https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-latest-2ea44f?style=for-the-badge&logo=github)](https://github.com/DozdikD/EasyVoice2Text/releases/latest)
![License: MIT](https://img.shields.io/badge/License-MIT-6e7681?style=for-the-badge)
![Rust](https://img.shields.io/badge/Rust-1.101-dea58f?style=for-the-badge&logo=rust&logoColor=white)

![демо](models/demo.gif)

</div>

---

## Содержание

- [🪶 Малый вес — большой плюс](#-малый-вес--большой-плюс)
- [🖥️ На каком железе](#-на-каком-железе)
- [🤔 Почему ещё одна диктовка?](#-почему-ещё-одна-диктовка)
- [⚡ Как это работает](#-как-это-работает)
- [🖱️ Жесты и управление](#-жесты-и-управление)
- [⚙️ Настройки меню](#-настройки-меню)
- [🚀 Установка](#-установка)
- [📄 CLI](#-cli)
- [🧰 Сборка из исходников](#-сборка-из-исходников)
- [📁 Файлы и хранение](#-файлы-и-хранение)
- [⚠️ Известные ограничения](#-известные-ограничения)
- [🧩 Заметки](#-заметки)
- [📄 Лицензия](#-лицензия)

---

## 🪶 Малый вес — большой плюс

Один из главных плюсов: весь набор — **~53 MB** распакованного (~42 MB в
архиве): приложение ~10 MB + языковая модель с детектором тишины ~39 MB.
Никакого установщика, рантайма и зависимостей: распаковал в любую папку —
запустил.

## 🖥️ На каком железе

- **ГПУ не нужна**: распознавание целиком на CPU. tinyasr — чистый Rust со
  своими SIMD-кернелами (AVX-512 VNNI / AVX2 / AVX на x86_64, NEON / dotprod
  на ARM) и INT4-моделью. По памяти: приложение в простое держит ~200 MB
  RAM (большинство — стек интерфейса egui/glow, не модель), первая запись
  загружает tinyasr (+~40 MB) — рабочий режим ~240 MB.
- **Скорость с запасом**: десятки× realtime — речь переводится в текст
  мгновенно даже на слабом железе.
- ГПУ участвует только в отрисовке интерфейса (виджет, пузырь, меню) — на
  качество распознавания не влияет.
- exe собран под x86_64, нужна Windows 10 или 11; на Windows-on-ARM работает через эмуляцию.

## 🤔 Почему ещё одна диктовка?

Большинство инструментов в духе Wispr Flow везут модели уровня Whisper:
сотни MB и часто GPU. EasyVoice2Text — противоположный полюс: **~53 MB
весь набор**, INT4 tinyasr на чистом CPU, мгновенный старт, и всё нужное
каждый день в комплекте: виджет-подсказка, автоостоп Silero и автопаст в
любое текстовое поле — в Notepad, браузере, терминале, TUI (OpenCode
включительно). Плюс паки ru/en/uk из коробки.

## ⚡ Как это работает

1. **Хоткей** (по умолчанию `Shift+Z`) — старт записи; повторное нажатие — стоп. В режиме push-to-talk запись идёт, пока клавиша зажата.
2. tinyasr стримит транскрипцию в «пузырь» над виджетом — слова видны в реальном времени.
3. По остановке текст копируется в буфер и отправляется `Ctrl+V` в окно, которое было активно в момент старта записи.
4. **Автоостоп**: запись сама заканчивается после тишины — пауза настраивается (2 / 5 / 10 с или своя, 1–60 с). Таймер идёт от последнего звука: голос его ставит на паузу.
5. **Активация голосом**: запись может начинаться и сама — по устойчивой речи, без хоткея (тумблер в меню, порог двигает ползунок чувствительности).
6. **Обновления**: приложение сверяется с GitHub при запуске, потом каждые полчаса; новая версия — тост под виджетом и активная кнопка «Обновить» в меню.

## 🖱️ Жесты и управление

| Действие | Как |
|---|---|
| Старт/стоп записи | Клик по виджету, либо хоткей |
| Push-to-talk | Зажать хоткей (тумблер в меню) |
| Меню настроек | Правый клик по виджету |
| Переместить виджет | Перетащить мышкой (позиция сохраняется) |
| Консоль отладки | `Ctrl+Shift+D` |
| Трей | ЛКМ — показать/скрыть виджет; двойной клик / ПКМ — меню |
| Закрыть меню | `Esc` или ✕ в шапке |
| Свернуть в трей | Кнопка «Скрыть виджет» в меню |

## ⚙️ Настройки меню

Группы зеркалят секции самого меню.

**Запись**

- **Активация голосом** — запись начинается сама, как только слышно устойчивую речь: без хоткея и удержания. Старт по 100 мс голоса выше порога (паузы до 120 мс не сбрасывают), pre-roll 0.7 с прикрывает начало фразы, кулдаун 1 с не даёт хвосту перезапустить запись. Два стука по столу подряд тоже стартуют запись (tap-to-start — фича). Ползунок чувствительности двигает и порог активации. Пока режим включён, хоткей и PTT молчат; клик по виджету остаётся ручным резервом.
- **Хоткей** — захват почти любой клавиши: буквы, цифры, пунктуация, Space / Enter / Esc, стрелки, PageUp/Down, Home/End, Insert/Delete, PrintScreen, F1…F12, numpad и его операторы.
- **Push-to-talk** — запись по удержанию хоткея вместо переключения.
- **Автоостоп по тишине** — пресеты паузы 2 / 5 / 10 с + свой интервал 1–60 с.
- **Звук** — тихие клики на старт и стоп записи (синтезируются, без файлов).

**Длина записи**

- **Длина записи** — кап 1 / 3 / 5 / 10 мин или ∞ (по умолчанию 3 мин). Строка видна только в сценарии «говори бесконечно»: активация голосом вкл + автоостоп выкл. С включённым автоостопом действует безопасный кап 90 с — бесконечный поток звука запись не затянет.

**Язык**

- **Язык модели** — English / Русский / Українська. Языки берутся из пакетов в папке `models\` рядом с exe: имена файлов = коды языков (`en-ru-uk.tzf` → коды `en`, `ru`, `uk`).
- **Язык интерфейса** — следует за языком модели: `ru` → русский, все остальные коды → английский; при первом запуске берётся системная локаль.

**Тема**

- **Тема** — тёмная/светлая (фоллоуит системную, переключается вручную).

**Микрофон**

- **Микрофон** — системный по умолчанию или любой обнаруженный устройство; отключённая гарнитура не исчезает из списка, а показывается отдельной строкой.
- **Чувствительность микрофона** — ползунок 0-100% (по умолчанию 50%): двигает сразу оба фильтра «это голос» — порог сырого уровня и вероятность VAD. Влево — шумные комнаты (строже), вправо — тихие микрофоны (мягче).

**Окно**

- **Обновления** — приложение сверяется с GitHub при запуске, потом каждые полчаса. Есть новее — тост «Новая версия vX.Y.Z» под виджетом (20 с) и зелёный бейдж на кнопке «Обновить»; клик скачивает zip с прогресс-баром, распаковывает, подменяет exe и перезапускает в новый билд. Нет обновления — кнопка серая: «Обновлений нет». Итог проверки виден в консоли отладки.
- **Автозапуск с Windows** — тумблер пишет путь к exe в автозагрузку (HKCU `Run`; перенёс сборку — просто переключи, запись обновится).
- **Свернуть в трей** — виджет исчезает, иконка остаётся в трее.
- **Подсказка жестов** — тултип с жестами при запуске (висит 5 с или пока не кликнешь).

## 🚀 Установка

1. Скачай релиз ([releases](https://github.com/DozdikD/EasyVoice2Text/releases)) и распакуй, например в `C:\Tools\EasyVoice2Text`.
2. Запусти `EasyVoice2Text.exe`.
3. Модель (~39 MB) лежит в папке `models\` рядом с exe и едет в архиве релиза — приложение ищет их при старте.

Первый запуск определяет язык системы (рус ↔ англ) и строит список языков по наличию `.tzf`-паков в `models\`. Если паки потерялись или побиты — вместо окна сообщение-диалог с подсказкой.

## 📄 CLI

| Флаг | Что делает |
|---|---|
| (без аргументов) | Обычный запуск: tray-иконка + виджет диктовки |
| `--selftest` | Прогон без окна и без mutex: шрифты, темы, рендер, модели — печатает `OK`/`FAIL` и код возврата |

`--selftest` работает даже когда приложение уже запущено (mutex для него не берётся) — удобно для CI и быстрых проверок.

## 🧰 Сборка из исходников

Нужны Rust (MSVC) и Visual Studio Build Tools (линкуется `C:\...lib`).

```powershell
cargo build --release        # бинарь: target\release\EasyVoice2Text.exe
cargo clippy --release -- -D warnings
```

В `models\` должны лежать `*.tzf` (пакеты языков), `silero_vad.onnx` и `tinypar.tpar` — exe ищет их относительно себя.

## 📁 Файлы и хранение

| Что | Где |
|---|---|
| Настройки (язык, хоткей, тема, PTT, автоостоп и пауза, звук, микрофон, чувствительность, активация голосом, длина записи, подсказка, автозапуск, позиция виджета) | `%APPDATA%\EasyVoice2Text\settings.ini` |
| Логи | Только в памяти: отладочная консоль (Ctrl+Shift+D), до 4000 строк; на диск ничего не пишется |
| Модель + языковые паки | `models\` рядом с exe |

## ⚠️ Известные ограничения

- **`Ctrl+V` может прибить IME**: виджет держит foreground во время записи, а вставка идёт в то окно, которое было активным в момент старта. Если в этот момент цель переключилась — буфер вставки может уйти в IME предыдущего окна.
- **Вставка не всегда завершается**: при очень большом тексте или занятом целевом окне часть буфера может не успеть вставиться (best-effort `SendInput`).

## 🧩 Заметки

- Приложение однопоточное по UI: эфемерные состояния (запись, буфер, язык) живут в памяти, настройки — в ini.
- Экран множественный: меню и пузырь клампятся в виртуальный экран (учитываются отрицательные координаты левого/верхнего монитора).
- Пакеты языков кэшируются; скан `models\` повторяется при каждом открытии меню — pack, уроненный на лету, появится сразу.
- Иконки: трей и окно виджета — один общий DIB через `CreateIconIndirect` (32 px, создаётся один раз за жизнь); иконка exe — отдельный ресурс `.ico` (16–256 px).
- `EV2T_LOG=1` при запуске включает stderr-логгер: жизненный цикл окон eframe/egui (создание/уничтожение viewports) виден в перенаправленном stderr — удобно для отладки окон.
- Сеть нужна только проверке обновлений (GitHub API); диктовка целиком локальная — ни звук, ни текст не уходят наружу.
- Автостоп пишет в консоль фактическую паузу и событие, которым дедлайн продлён в последний раз (`autostop: X.X s since last voice, armed by 'level|words|eou'`).
- Полная история изменений по версиям — в [CHANGELOG.md](CHANGELOG.md).

## 📄 Лицензия

Код — **MIT** ([LICENSE](LICENSE)). Языковая модель и раннер tinyasr распространяются
авторами [tinyasr](https://github.com/dkaraush/tinyasr) под **Apache-2.0**, детектор
тишины Silero VAD — под **MIT**.

---

<a id="english"></a>

<div align="center">

[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-1f6feb?style=for-the-badge&logo=googletranslate&logoColor=white)](#russian)
[![English](https://img.shields.io/badge/English-1f6feb?style=for-the-badge&logo=googletranslate&logoColor=white)](#english)

# 🎙️ EasyVoice2Text

**Voice dictation for Windows and OpenCode TUI**

Press the hotkey, click the widget — or just start talking → the text pastes itself into the active window.
Everything is local: [tinyasr](https://github.com/dkaraush/tinyasr), no cloud, no network latency.

[![Release](https://img.shields.io/github/v/release/DozdikD/EasyVoice2Text?style=for-the-badge&color=1f6feb)](https://github.com/DozdikD/EasyVoice2Text/releases)
[![Download](https://img.shields.io/badge/Download-latest-2ea44f?style=for-the-badge&logo=github)](https://github.com/DozdikD/EasyVoice2Text/releases/latest)
![License: MIT](https://img.shields.io/badge/License-MIT-6e7681?style=for-the-badge)
![Rust](https://img.shields.io/badge/Rust-1.101-dea58f?style=for-the-badge&logo=rust&logoColor=white)

![demo](models/demo.gif)

</div>

---

## Table of contents

- [🪶 Small footprint — big plus](#-small-footprint--big-plus)
- [🖥️ What hardware you need](#-what-hardware-you-need)
- [🤔 Why yet another dictation app?](#-why-yet-another-dictation-app)
- [⚡ How it works](#-how-it-works)
- [🖱️ Gestures and controls](#-gestures-and-controls)
- [⚙️ Menu settings](#-menu-settings)
- [🚀 Installation](#-installation)
- [📄 CLI](#-cli)
- [🧰 Building from source](#-building-from-source)
- [📁 Files and storage](#-files-and-storage)
- [⚠️ Known limitations](#-known-limitations)
- [🧩 Notes](#-notes)
- [📄 License](#-license)

---

## 🪶 Small footprint — big plus

One of the main advantages: the whole set is **~53 MB** unpacked (~42 MB in
the archive): the app is ~10 MB + the language model with the silence
detector is ~39 MB. No installer, runtime or dependencies: unzip into any
folder — done.

## 🖥️ What hardware you need

- **No GPU required**: recognition runs entirely on the CPU. tinyasr is pure
  Rust with its own SIMD kernels (AVX-512 VNNI / AVX2 / AVX on x86_64,
  NEON / dotprod on ARM) and an INT4 model. Memory: the app idles at ~200 MB
  of RAM (most of it the egui/glow UI stack, not the model), the first
  recording loads tinyasr (+~40 MB) — ~240 MB in regular use.
- **Speed to spare**: dozens× realtime — speech turns into text instantly
  even on weak hardware.
- The GPU only draws the UI (widget, bubble, menu) — it does not affect
  recognition quality.
- The exe is built for x86_64 and needs Windows 10 or 11; on Windows-on-ARM it runs through emulation.

## 🤔 Why yet another dictation app?

Most Wispr-Flow-style tools ship Whisper-class models: hundreds of MB and
often a GPU. EasyVoice2Text is the opposite pole — **~53 MB total**, INT4
tinyasr on plain CPU, instant start, and the trio you actually use every
day: a hint widget, Silero autostop, and auto-paste into any text field —
Notepad, browsers, terminals, TUIs (OpenCode included). Plus ru/en/uk
language packs out of the box.

## ⚡ How it works

1. **Hotkey** (`Shift+Z` by default) — start recording; press again — stop. In push-to-talk mode recording lasts while the key is held.
2. tinyasr streams the transcription into a «bubble» above the widget — words appear in real time.
3. On stop, the text is copied to the clipboard and sent as `Ctrl+V` to the window that was active when recording started.
4. **Autostop**: recording ends on its own after silence — the pause is configurable (2 / 5 / 10 s or a custom 1–60 s). The timer counts from the last sound: your voice resets it.
5. **Voice activation**: recording can also start by itself — on sustained speech, no hotkey (a menu toggle; the sensitivity slider moves the trigger gate).
6. **Updates**: the app checks GitHub at launch, then every 30 minutes; a newer release shows a toast under the widget and activates the **Update** button in the menu.

## 🖱️ Gestures and controls

| Action | How |
|---|---|
| Start/stop recording | Click the widget, or the hotkey |
| Push-to-talk | Hold the hotkey (toggle in the menu) |
| Settings menu | Right-click the widget |
| Move the widget | Drag it with the mouse (position is saved) |
| Debug console | `Ctrl+Shift+D` |
| Tray | Left-click — show/hide the widget; double-click / right-click — menu |
| Close the menu | `Esc` or ✕ in the header |
| Collapse to tray | «Hide widget» button in the menu |

## ⚙️ Menu settings

Groups mirror the menu's own sections.

**Recording**

- **Voice activation** — a recording starts by itself as soon as sustained speech is heard: no hotkey, no holding. The trigger fires on 100 ms of above-gate voice (pauses up to 120 ms do not reset it), a 0.7 s pre-roll keeps the first word, and a 1 s cooldown stops the phrase's own tail from re-triggering it. Two desk taps in a row start a recording too (tap-to-start is a feature). The mic sensitivity slider moves the trigger gate too. While the mode is on, the hotkey and PTT are muted; the widget click remains the manual reserve.
- **Hotkey** — capture almost any key: letters, digits, punctuation, Space / Enter / Esc, arrows, PageUp/Down, Home/End, Insert/Delete, PrintScreen, F1…F12, numpad and its operators.
- **Push-to-talk** — record while holding the hotkey instead of toggling.
- **Autostop on silence** — pause presets 2 / 5 / 10 s + a custom 1–60 s interval.
- **Sound** — quiet clicks on recording start and stop (synthesized, no files).

**Recording length**

- **Recording length** — a 1 / 3 / 5 / 10 min or unlimited (∞) cap (default 3 min). The row appears only for the talk-forever scenario: voice activation on with autostop off. With autostop on a fixed 90 s safety cap applies — a never-ending stream of sound cannot stretch a recording forever.

**Language**

- **Model language** — English / Русский / Українська. Languages come from the packs in the `models\` folder next to the exe: file names = language codes (`en-ru-uk.tzf` → codes `en`, `ru`, `uk`).
- **Interface language** — follows the model language: `ru` → Russian, every other code → English; the system locale is used on first run.

**Theme**

- **Theme** — dark/light (follows the system, can be switched manually).

**Microphone**

- **Microphone** — the system default or any detected device; a disconnected headset does not vanish from the list but is shown as a separate row.
- **Mic sensitivity** — a 0-100% slider (default 50%) that moves both "counts as voice" gates at once: the raw level threshold and the VAD probability. Left = noisy rooms (stricter), right = quiet mics (more lenient).

**Window**

- **Updates** — the app checks GitHub at launch, then every 30 minutes. A newer release shows a «New version vX.Y.Z» toast under the widget (20 s) and a green badge on the **Update** button; clicking it downloads the zip with a progress bar, unpacks, swaps the exe and relaunches into the new build. No update → the button is grey: «No updates». The check result is visible in the debug console.
- **Start with Windows** — the toggle writes the exe path to autostart (HKCU `Run`; moved the build — just flip the toggle, the entry updates).
- **Collapse to tray** — the widget disappears, the icon stays in the tray.
- **Gestures hint** — a tooltip with gestures at launch (shows for 5 s or until you click).

## 🚀 Installation

1. Download a release ([releases](https://github.com/DozdikD/EasyVoice2Text/releases)) and unzip it, e.g. into `C:\Tools\EasyVoice2Text`.
2. Run `EasyVoice2Text.exe`.
3. The model (~39 MB) lives in the `models\` folder next to the exe and ships inside the release archive; the app locates it at startup.

The first run detects the system language (rus ↔ eng) and builds the language list from the `.tzf` packs present in `models\`. Lost or broken packs open a message box instead of the widget.

## 📄 CLI

| Flag | What it does |
|---|---|
| (no arguments) | Normal launch: tray icon + dictation widget |
| `--selftest` | Run without a window and without the mutex: fonts, themes, rendering, models — prints `OK`/`FAIL` and an exit code |

`--selftest` works even when the app is already running (it skips the mutex) — handy for CI and quick checks.

## 🧰 Building from source

You need Rust (MSVC) and Visual Studio Build Tools (it links against `C:\...lib`).

```powershell
cargo build --release        # binary: target\release\EasyVoice2Text.exe
cargo clippy --release -- -D warnings
```

`models\` must contain `*.tzf` (language packs), `silero_vad.onnx` and `tinypar.tpar` — the exe finds them relative to itself.

## 📁 Files and storage

| What | Where |
|---|---|
| Settings (language, hotkey, theme, PTT, autostop and pause, sound, microphone, sensitivity, voice activation, recording length, hint, autostart, widget position) | `%APPDATA%\EasyVoice2Text\settings.ini` |
| Logs | Memory only: the debug console (Ctrl+Shift+D), up to 4000 lines; nothing is written to disk |
| Model + language packs | `models\` next to the exe |

## ⚠️ Known limitations

- **`Ctrl+V` can hit the IME**: the widget holds the foreground while recording, and the paste goes to the window that was active at the start. If the target changed in the meantime, the paste buffer may land in the IME of the previous window.
- **Paste does not always complete**: with very large text or a busy target window, part of the buffer may not make it in (best-effort `SendInput`).

## 🧩 Notes

- The app is single-threaded for the UI: ephemeral state (recording, buffer, language) lives in memory, settings in the ini.
- Multi-monitor: the menu and bubble are clamped to the virtual screen (negative coordinates of a left/top monitor are taken into account).
- Language packs are cached; the `models\` scan repeats on every menu open — a pack dropped in on the fly shows up immediately.
- Icons: the tray and the widget window share one DIB via `CreateIconIndirect` (32 px, created once per lifetime); the exe icon is a separate `.ico` resource (16–256 px).
- `EV2T_LOG=1` at launch installs a stderr logger: the eframe/egui window lifecycle (viewport creation/destruction) becomes visible on a redirected stderr — handy for window debugging.
- The network is only used for update checks (GitHub API); dictation is fully local — no audio or text ever leaves the machine.
- The autostop logs its actual pause and the event that last extended the deadline (`autostop: X.X s since last voice, armed by 'level|words|eou'`).
- Full per-version change history lives in [CHANGELOG.md](CHANGELOG.md).

## 📄 License

The code is **MIT** ([LICENSE](LICENSE)). The tinyasr language model and runner are
distributed by the [tinyasr](https://github.com/dkaraush/tinyasr) authors under
**Apache-2.0**; the Silero VAD silence detector is under **MIT**.

