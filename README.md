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

## 🪶 Почему EasyVoice2Text

- **~53 МБ весь набор** (~42 МБ в архиве): приложение ~10 МБ + языковая модель с детектором тишины ~39 МБ. Никакого установщика, рантайма и зависимостей: распаковал в любую папку — запустил.
- **ГПУ не нужна**: распознавание целиком на CPU. tinyasr — чистый Rust со своими SIMD-кернелами (AVX-512 VNNI / AVX2 / AVX на x86_64, NEON / dotprod на ARM) и INT4-моделью. Скорость с запасом: речь в текст — в десятки раз быстрее realtime, даже на слабом железе.
- **По памяти**: в простое ~190 МБ RAM (модель грузится при старте; большинство — стек интерфейса egui/glow); первая запись поднимает decoder-сессию (+~12 МБ, пик ~200 МБ) — после остановки память возвращается к базовой. ГПУ участвует только в отрисовке интерфейса (виджет, пузырь, меню).
- **Против полюсов**: инструменты в духе Wispr Flow везут модели уровня Whisper — сотни МБ и часто GPU. Здесь противоположный полюс: INT4 tinyasr на чистом CPU, мгновенный старт, и всё нужное каждый день в комплекте — виджет-подсказка, автоостоп Silero, автопаст в любое текстовое поле (Notepad, браузер, терминал, TUI — OpenCode включительно). Паки ru/en/uk из коробки.
- exe собран под x86_64, нужна Windows 10 или 11; на Windows-on-ARM работает через эмуляцию.

## ⚡ Как это работает

1. **Хоткей** (по умолчанию `Shift+Z`) — старт записи; повторное нажатие — стоп. В режиме push-to-talk запись идёт, пока клавиша зажата.
2. tinyasr стримит транскрипцию в «пузырь» над виджетом — слова видны в реальном времени.
3. По остановке текст копируется в буфер и отправляется `Ctrl+V` в окно, которое было активно в момент старта записи.
4. **Автоостоп**: запись сама заканчивается после тишины — пауза настраивается (2 / 5 / 10 с или своя, 1–60 с). Таймер идёт от последнего звука: голос его сбрасывает.
5. **Активация голосом**: запись может начинаться и сама — по устойчивой речи, без хоткея (тумблер в меню; порог смещается ползунком чувствительности).
6. **Обновления**: приложение сверяется с GitHub при запуске, потом каждые полчаса; новая версия — тост под виджетом и активная кнопка «Обновить» в меню.

## 🖱️ Жесты и управление

| Действие | Как |
|---|---|
| Старт/стоп записи | Клик по виджету, либо хоткей |
| Push-to-talk | Зажать хоткей (тумблер в меню) |
| Меню настроек | Правый клик по виджету |
| Переместить виджет | Перетащить мышкой (позиция сохраняется) |
| Консоль отладки | `Ctrl+Shift+D` |
| Трей | ЛКМ (одиночный или двойной клик) — показать/скрыть виджет; ПКМ — меню настроек |
| Закрыть меню | `Esc` или ✕ в шапке |
| Свернуть в трей | Кнопка «Скрыть виджет» в меню |

## ⚙️ Настройки меню

Группы зеркалят секции меню; всё автосохраняется при изменении.

**Запись**

- **Активация голосом** — запись начинается сама по устойчивой речи. Старт по 100 мс голоса выше порога (паузы до 120 мс не сбрасывают), pre-roll 0.7 с прикрывает начало фразы, кулдаун 1 с не даёт хвосту перезапустить запись; два стука по столу подряд тоже запускают (tap-to-start — фича). Пока режим включён, хоткей и PTT молчат; клик по виджету остаётся ручным резервом.
- **Хоткей** — захват почти любой клавиши: буквы, цифры, пунктуация, Space / Enter / Esc, стрелки, PageUp/Down, Home/End, Insert/Delete, PrintScreen, F1…F12, numpad.
- **Push-to-talk** — запись по удержанию хоткея вместо переключения.
- **Автоостоп по тишине** — пресеты паузы 2 / 5 / 10 с + свой интервал 1–60 с.
- **Звук** — тихие клики на старт и стоп записи (синтезируются, без файлов).

**Длина записи** — кап 1 / 3 / 5 / 10 мин или ∞ (по умолчанию 3 мин). Строка видна только в сценарии «говори бесконечно»: активация голосом вкл + автоостоп выкл. С включённым автоостопом действует безопасный кап 90 с.

**Язык** — модель: English / Русский / Українська (паки в `models\` рядом с exe: имена файлов = коды, `en-ru-uk.tzf` → `en`, `ru`, `uk`). Интерфейс следует за языком модели; при первом запуске берётся системная локаль.

**Тема** — тёмная/светлая (фоллоуит системную, переключается вручную).

**Микрофон** — системный по умолчанию или любое устройство (отключённая гарнитура не исчезает, а показывается отдельной строкой). Чувствительность 0–100% (по умолчанию 50%) двигает сразу оба фильтра «это голос»: порог сырого уровня и вероятность VAD. Влево — шумные комнаты, вправо — тихие микрофоны.

**Окно**

- **Обновления** — проверка GitHub при запуске и каждые полчаса; новая версия — тост и активная кнопка «Обновить» (скачает, распакует, перезапустит). Нет обновления — кнопка серая.
- **Автозапуск с Windows** — путь к exe пишется в автозагрузку (HKCU `Run`; перенёс сборку — просто переключи, запись обновится).
- **Свернуть в трей** — виджет исчезает, иконка остаётся.
- **Подсказка жестов** — тултип с жестами при запуске (висит 5 с или пока не кликнешь).

## 🚀 Установка

1. Скачай релиз ([releases](https://github.com/DozdikD/EasyVoice2Text/releases)) и распакуй, например в `C:\Tools\EasyVoice2Text`.
2. Запусти `EasyVoice2Text.exe`.
3. Модель (~39 МБ) лежит в `models\` рядом с exe и едет в архиве релиза — приложение ищет её при старте.

Первый запуск определяет язык системы (рус ↔ англ) и строит список языков по наличию `.tzf`-паков в `models\`. Если паки потерялись или побиты — вместо окна диалог с подсказкой.

## 📄 CLI

| Флаг | Что делает |
|---|---|
| (без аргументов) | Обычный запуск: tray-иконка + виджет диктовки |
| `--selftest` | Прогон без окна и без mutex: шрифты, темы, рендер, модели — печатает `OK`/`FAIL` и код возврата |

`--selftest` работает даже когда приложение уже запущено (mutex для него не берётся) — удобно для CI и быстрых проверок.

## 🧰 Сборка из исходников

Нужны Rust (MSVC) и Visual Studio Build Tools.

```powershell
cargo build --release        # бинарь: target\release\EasyVoice2Text.exe
cargo clippy --release -- -D warnings
```

В `models\` должны лежать `*.tzf` (пакеты языков), `silero_vad.onnx` и `tinypar.tpar` — exe ищет их относительно себя.

## 📁 Файлы и хранение

| Что | Где |
|---|---|
| Настройки (язык, хоткей, тема, PTT, автоостоп, звук, микрофон, чувствительность, активация голосом, длина записи, подсказка, автозапуск, позиция виджета) | `%APPDATA%\EasyVoice2Text\settings.ini` |
| Логи | Только в памяти: отладочная консоль (Ctrl+Shift+D), до 4000 строк; на диск ничего не пишется |
| Модель + языковые паки | `models\` рядом с exe |

## ⚠️ Известные ограничения

- **`Ctrl+V` может уйти в IME**: виджет держит foreground во время записи, а вставка идёт в окно, активное в момент старта. Если цель переключилась — буфер может уйти в IME предыдущего окна.
- **Вставка не всегда завершается**: при очень большом тексте или занятом целевом окне часть буфера может не успеть вставиться (best-effort `SendInput`).

## 🧩 Заметки

- Приложение однопоточное по UI: эфемерные состояния (запись, буфер, язык) живут в памяти, настройки — в ini.
- Мульти-монитор: меню и пузырь клампятся в виртуальный экран (отрицательные координаты левого/верхнего монитора учитываются).
- Языковые паки кэшируются; скан `models\` повторяется при каждом открытии меню — пак, уроненный на лету, появится сразу.
- Иконки: трей и окно виджета — один общий DIB через `CreateIconIndirect` (32 px, один раз за жизнь); иконка exe — ресурс `.ico` (16–256 px).
- `EV2T_LOG=1` при запуске включает stderr-логгер: жизненный цикл окон eframe/egui виден в перенаправленном stderr — удобно для отладки окон.
- Сеть нужна только проверке обновлений (GitHub API); диктовка целиком локальная — ни звук, ни текст не уходят наружу.
- Автостоп пишет в консоль фактическую паузу и событие, которым дедлайн продлён в последний раз (`autostop: X.X s since last voice, armed by 'level|words|eou'`).
- Полная история изменений — в [CHANGELOG.md](CHANGELOG.md).

## 📄 Лицензия

Код — **MIT** ([LICENSE](LICENSE)). Языковая модель и раннер tinyasr распространяются авторами [tinyasr](https://github.com/dkaraush/tinyasr) под **Apache-2.0**, детектор тишины Silero VAD — под **MIT**.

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

## 🪶 Why EasyVoice2Text

- **~53 MB for the whole set** (~42 MB in the archive): the app ~10 MB + the language model with the silence detector ~39 MB. No installer, runtime or dependencies: unzip into any folder — done.
- **No GPU required**: recognition runs entirely on the CPU. tinyasr is pure Rust with its own SIMD kernels (AVX-512 VNNI / AVX2 / AVX on x86_64, NEON / dotprod on ARM) and an INT4 model. Speed to spare: speech turns into text dozens of times faster than realtime, even on weak hardware.
- **Memory**: the app idles at ~190 MB of RAM (the model loads at startup; most of it the egui/glow UI stack); the first recording spins up the decoder session (+~12 MB, ~200 MB peak) — the memory returns to baseline after it stops. The GPU only draws the UI (widget, bubble, menu).
- **The opposite pole**: Wispr-Flow-style tools ship Whisper-class models — hundreds of MB and often a GPU. Here it is the other way around: INT4 tinyasr on plain CPU, instant start, and the trio you actually use every day in the box — a hint widget, Silero autostop, and auto-paste into any text field (Notepad, browsers, terminals, TUIs — OpenCode included). ru/en/uk language packs out of the box.
- The exe is built for x86_64 and needs Windows 10 or 11; on Windows-on-ARM it runs through emulation.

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
| Tray | Left-click (single or double) — show/hide the widget; right-click — settings menu |
| Close the menu | `Esc` or ✕ in the header |
| Collapse to tray | «Hide widget» button in the menu |

## ⚙️ Menu settings

Groups mirror the menu's own sections; everything autosaves on change.

**Recording**

- **Voice activation** — a recording starts by itself on sustained speech. The trigger fires on 100 ms of above-gate voice (pauses up to 120 ms do not reset it), a 0.7 s pre-roll keeps the first word, and a 1 s cooldown stops the phrase's own tail from re-triggering it; two desk taps in a row start a recording too (tap-to-start is a feature). While the mode is on, the hotkey and PTT are muted; the widget click remains a manual fallback.
- **Hotkey** — captures almost any key: letters, digits, punctuation, Space / Enter / Esc, arrows, PageUp/Down, Home/End, Insert/Delete, PrintScreen, F1…F12, numpad.
- **Push-to-talk** — record while holding the hotkey instead of toggling.
- **Autostop on silence** — pause presets 2 / 5 / 10 s + a custom 1–60 s interval.
- **Sound** — quiet clicks on recording start and stop (synthesized, no files).

**Recording length** — a 1 / 3 / 5 / 10 min or unlimited (∞) cap (default 3 min). The row appears only for the talk-forever scenario: voice activation on with autostop off. With autostop on a fixed 90 s safety cap applies.

**Language** — the model: English / Русский / Українська (packs in `models\` next to the exe: file names = language codes, `en-ru-uk.tzf` → `en`, `ru`, `uk`). The interface follows the model language; the system locale is used on first run.

**Theme** — dark/light (follows the system, can be switched manually).

**Microphone** — the system default or any detected device (a disconnected headset does not vanish from the list but is shown as a separate row). Sensitivity 0–100% (default 50%) moves both "counts as voice" gates at once: the raw level threshold and the VAD probability. Left = noisy rooms, right = quiet mics.

**Window**

- **Updates** — GitHub check at launch and every 30 minutes; a newer release shows a toast and activates the **Update** button (downloads, unpacks and relaunches into the new build). No update → the button is grey.
- **Start with Windows** — the toggle writes the exe path to autostart (HKCU `Run`; moved the build — just flip the toggle, the entry updates).
- **Collapse to tray** — the widget disappears, the icon stays.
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

You need Rust (MSVC) and Visual Studio Build Tools.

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

The code is **MIT** ([LICENSE](LICENSE)). The tinyasr language model and runner are distributed by the [tinyasr](https://github.com/dkaraush/tinyasr) authors under **Apache-2.0**; the Silero VAD silence detector is under **MIT**.