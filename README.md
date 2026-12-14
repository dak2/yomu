<img src="assets/yomu-128.png" alt="Yomu icon" width="80" height="80">

# Yomu

**AI writes. You read.**

A blazing-fast, lightweight code editor for the age of AI.

No LSP. No extensions. Just code, diffs, and a terminal.

Yomu helps you understand the code an agent wrote. Read a file alongside its Git diff, ask a question about a specific line, and run the tests in the same window. You can edit the code in place.

Yomu is built with Rust and egui for Apple Silicon Macs and x86-64 Linux.

## Quick start

Install the prebuilt executable with [Homebrew](https://github.com/dak2/homebrew-tap) on Apple Silicon macOS or x86-64 Linux.

```sh
brew install dak2/tap/yomu
yomu --version
yomu .
```

Use `brew update` and `brew upgrade dak2/tap/yomu` to upgrade. If you have another copy on PATH, use `which -a yomu` to check which one runs.

For a standalone download, see [Releases](https://github.com/dak2/yomu/releases/latest). The macOS archive contains Yomu.app. On Linux, extract the archive and run `./yomu .`.

### Install from source

Install Rust and Cargo, then build Yomu from source.

```sh
git clone https://github.com/dak2/yomu.git
cd yomu
cargo install --locked --path .
```

## Open a project

With the executable on your PATH under the name `yomu`, open the current directory with:

```sh
yomu .
```

Without a path, Yomu restores the last folder you opened. If that folder is unavailable, it falls back to the working directory or your home directory. An explicit file or directory takes priority. You can also drop a file or folder onto the window.

### macOS

Run `./macos/bundle.sh` from the repository root to build a local app bundle. The script prints the path when it finishes. Open **Yomu.app** and press **⌘O** to choose a repository. The app is signed locally and has not been notarized by Apple. To run it from the directory containing the app bundle, use:

```sh
./Yomu.app/Contents/MacOS/yomu /path/to/project
```

### Linux

The Linux build targets Ubuntu 22.04 (glibc 2.35) or newer and needs X11 or Wayland with OpenGL. Install Noto Sans CJK for Japanese text. Both platforms need `git` on PATH to show diffs.

## Read and review

Click a file in the tree to open it. Right-click a line and choose **Copy line** to copy it.

| View | Before | After |
| --- | --- | --- |
| Diff | Git index | Working tree |
| Staged | HEAD | Git index |

Both views cover tracked files under the selected folder. With a file open, the editor stays on the left and the comparison opens on the right. Otherwise, the comparison fills the workspace. Click the same button again or use **×** to close it.

Scroll the editor independently of the comparison. The two sides of a diff scroll together. Drag the divider to resize the panes or double-click it to reset their widths. **Diff** refreshes when you save. Press **⌘R** or **Ctrl+R** to pick up changes made outside Yomu.

## Search across files

Click the magnifying glass beside **Files** or press **⌘⇧F** on macOS or **Ctrl+Shift+F** on Linux. Type a literal string to search the open folder. Toggle **Aa** to match case. Enable `.*` to use a regular expression, such as `^fn\s+\w+` to find Rust function declarations at the start of a line. Use the arrow keys and **Enter** in the search field, or click a result, to jump to the matching line. The sidebar stays open so you can compare results. Press **Esc** or click **×** to close it.

Patterns apply to one line at a time. Yomu treats punctuation literally unless regular expressions are enabled. Both modes run inside the editor without passing input to the shell or an agent. Queries are limited to 512 characters. Control characters, directional overrides, invalid expressions, and overly complex patterns are rejected. Lookaround and backreferences are unsupported.

Search runs in the background after a short typing pause. It includes unsaved changes to the current file, follows ignore rules, and skips Git metadata, symlinks, binary files, and files larger than 16 MiB. Results show the first match on each of up to 1,000 matching lines in UTF-8 files. Use the shortcut again to refresh the results after edits.

## Ask about a line

1. Click a line number, or right-click editable code and choose **Ask about this line**. In read-only files and diffs, you can also double-click the line.
2. Choose an installed agent and type your question. Yomu remembers the agent until you quit.
3. Press **Enter** or click **Send**. The input stays open for follow-ups. Close it with **Esc** or **×** and click the same line number to reopen the thread.

A question about line 2 of `lib/test.rb` reaches the selected CLI in this form:

```text
[lib/test.rb:2]   def run
What calls this method?
```

Yomu includes up to 512 characters of the line. A diff prompt includes the comparison type, displayed line number, and Git file header. **Check the line for sensitive information before sending it.** Agents can modify files according to their permissions. They see the saved file on disk, which may differ from the current buffer.

The first message starts the CLI in the project directory with the prompt as an argument. Follow-ups use paste and Enter in the same dedicated terminal tab. Yomu cannot tell whether the CLI is waiting for a prompt or an approval. Handle pending requests in the terminal first. If the CLI cannot accept a paste, Yomu keeps the draft. Sessions started manually in a shell or another terminal do not receive inline messages.

Threads share the session in each agent tab. Yomu extracts replies from the terminal output after each prompt. Long output, progress updates, or screen redraws can leave gaps or extra text. Check the terminal for the full response and approval requests.

Yomu keeps up to 128 exchanges in memory for the current project. Threads stay at their original line numbers when edits move code. Switching projects or quitting clears the history.

### Agent discovery

Install and authenticate the CLI you want to use. When you first open inline chat, Yomu looks for executables in this order and selects the first available agent.

| Agent | Executable |
| --- | --- |
| Codex | `codex` |
| Claude Code | `claude` |
| Gemini CLI | `gemini` |
| OpenCode | `opencode` |
| Cursor Agent | `cursor-agent` |

Yomu checks absolute directories on PATH, common locations such as Homebrew, and the following directories under your home folder: `.local/bin`, `.opencode/bin`, `.bun/bin`, `.npm-global/bin`, and `.volta/bin`. On macOS it also checks the ChatGPT app for Codex. The first matching executable wins. Discovery does not launch agents or check their versions or sign-in status.

Run `yomu --list-agents` to print names and paths. After the first scan, **⌘R** or **Ctrl+R** refreshes discovery without stopping running sessions. If PATH changes, restart Yomu from a shell with the new PATH. If you see **No agents found**, sending is disabled.

## Edit and save

Click to edit or double-click to select a word. A dot beside the filename marks unsaved changes. Yomu saves one second after your last edit and waits for IME composition to finish. Save immediately with **⌘S** or **Ctrl+S**.

When switching files, reloading, or closing the window with unsaved edits, choose **Save**, **Discard**, or **Cancel**. If the file changes on disk, Yomu stops the save. Copy your edits before reloading.

Yomu edits writable UTF-8 files up to 512 KiB. Diffs, binary files, larger files, files with multiple hard links, and unsupported encodings or line endings are read-only. Saving preserves LF or CRLF, the UTF-8 BOM, and executable permissions. Yomu replaces the original with a temporary file in the same directory. Extended attributes and custom ACLs may be lost.

## Terminal

Click the terminal icon to open a single shell. Agent tabs appear when you send an inline message. Click **+** for another login shell in the same folder and **×** beside an extra shell to close it. Yomu asks before closing a running shell. Hiding the panel keeps sessions alive. Exit all sessions before switching projects. Quitting Yomu closes the shells.

Click inside the terminal to give it keyboard focus. A dot beside the tabs shows which panel receives input. The terminal accepts arrow keys, Tab, Esc, Ctrl+C, F1 through F12, and Japanese IME input. Commands run with your usual file permissions.

Scroll with the wheel, trackpad, scrollbar, or **Shift+Page Up/Down**. Use **Shift+Home/End** to reach the top or bottom, or **⌘↑/↓** on macOS. Yomu starts Codex with `--no-alt-screen` to preserve scrollback. Full-screen programs using the alternate screen handle wheel events themselves.

## Shortcuts and Help

Click **?** or press **F1** to open Help. While the terminal has focus, it receives F1, so use **?**. Press **Esc** or click **Back** to return. Help defaults to English and remembers your language selection. You can switch between English and Japanese independently of the macOS and Linux shortcut lists.

| Action | macOS | Linux |
| --- | --- | --- |
| Open a folder | ⌘O | Ctrl+O |
| Toggle the file tree | ⌘B | Ctrl+B |
| Find a file by partial path | ⌘P | Ctrl+P |
| Search text across files | ⌘⇧F | Ctrl+Shift+F |
| Reload | ⌘R | Ctrl+R |
| Toggle terminal | ⌘J or Ctrl+Backtick | Ctrl+Backtick |
| Move focus between terminal and open chat | ⌘⇧J | Ctrl+Shift+J |
| Save | ⌘S | Ctrl+S |
| Undo | ⌘Z | Ctrl+Z |
| Redo | ⌘⇧Z | Ctrl+Shift+Z |

## Appearance

Use the theme menu in the upper right to choose **Terafox** (default), **Midnight**, **Plum**, or **Carbon**. Yomu remembers your choice. The terminal follows the theme for its 16 standard colors and preserves explicit RGB colors from programs.

Code, diffs, and terminal text use 16 pt BlexMono Nerd Font Mono Regular when installed. Yomu looks for `BlexMonoNerdFontMono-Regular.ttf` in locations including `~/Library/Fonts` on macOS and `~/.local/share/fonts` on Linux. It falls back to a built-in font. Yomu does not bundle BlexMono or track changes to Ghostty settings.

## Build and measure

With Rust and Cargo installed, run these commands from the directory containing this README.

```sh
cargo test --release --locked
cargo build --release --locked
./target/release/yomu .
./target/release/yomu --bench src/main.rs
```

The benchmark reads the file, lays out the first frame at 1120 × 740 points, generates drawing meshes, and exits. It excludes window creation, GPU work, and display time. Normal startup reports the time to prepare the first UI on standard error.

At startup, Yomu lists only the top-level directory. It loads children when you expand a folder and starts indexing when you first search. It caches editable text layouts and draws only visible rows of large previews. Syntax highlighting works line by line. Previews cover the first 16 MiB, line rendering is limited to 4,096 characters, and file search covers up to 100,000 files. One terminal panel holds multiple tabs. Complex terminal UIs and IME workflows have limited test coverage.

### Memory measurements

These historical measurements compare release builds before and after rendering optimizations on an Apple Silicon Mac on December 13, 2026. The window was 1120 × 740 points with a 16 pt font. Values are the app process's physical footprint in MiB, measured with `proc_pid_rusage` and `ri_phys_footprint`. Shell and agent processes are excluded.

| Workload | Before (MiB) | After (MiB) |
| --- | ---: | ---: |
| Folder open | 134.7 | 38.8 |
| Rust file with 1,310 lines and 47,450 bytes | 173.4 | 44.8 |
| Eight copies of the same file, 10,480 lines | 254.5 | 76.7 |
| Highest observed footprint while typing 60 characters | 283.8 | 87.0 |

For each of the first three workloads, four samples taken about 170 ms apart, starting 2.8 seconds after launch, returned the same value. Instrumented builds typed 60 characters at 50 ms intervals into the 1,310-line file. Sampling ran from launch through autosave, with 120 readings about 50 ms apart. Shorter peaks may have gone unobserved.

On macOS, the CPU renders directly into an IOSurface. With a folder open, `vmmap` showed IOSurface memory falling from 63.3 MiB to 12.7 MiB. Yomu maps the system Japanese font read-only. On both platforms, it keeps drawing data for visible code and 32 extra lines on either side. Other lines retain character positions for selection and cursor movement.

Window size, display scale, and content affect memory use. Linux uses OpenGL, so the macOS measurements do not apply there.

## Releasing

Update the version in Cargo.toml, Cargo.lock and macos/Info.plist. Push a matching stable tag such as `v0.1.0` to run tests and build both archives. The release workflow publishes them together with SHA256SUMS. The Homebrew tap checks for new releases hourly and also supports a manual sync.

## License

[MIT](LICENSE)
