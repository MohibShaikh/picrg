<div align="center">

<img src="assets/magpic.png" width="640" alt="picrg's welcome screen: a pixel-art magpie with a gold monocle, carrying a photo">

# picrg

**Find any screenshot by the words in it.** Like ripgrep, for images.

[![CI](https://github.com/MohibShaikh/picrg/actions/workflows/ci.yml/badge.svg)](https://github.com/MohibShaikh/picrg/actions/workflows/ci.yml)

<img src="assets/demo.gif" alt="Twelve screenshots in a folder. Searching for connection refused picks out the three that contain it, and one opens with the line highlighted.">

<sub>The screenshots are made up. The matches and their positions are picrg's real output.</sub>

</div>

You remember a screenshot said "connection refused" but not which one it was. Now you can search for it.

| 434 screenshots | Time |
|---|---|
| First search, reads every image | 64 s |
| Every search after that | 0.04 s |

I measured that on a 2017 laptop CPU (i7-8650U) with no GPU.

- **Private.** Everything runs on your machine. The OCR models are inside the program, so it never needs the network.
- **One file.** No Python, no server, nothing to set up.
- **Works like rg.** It has the same `path:line` output, exit codes and common flags.
- **Made for AI agents too.** They can find the right screenshot without opening every one.

## Install

```sh
npm install -g picrg
```

or `cargo install picrg`, or download it from [Releases](https://github.com/MohibShaikh/picrg/releases).

It runs on Linux (x64 and arm64, glibc 2.39 or newer, such as Ubuntu 24.04) and Windows x64. It doesn't work on macOS yet.

## Use

```sh
picrg "error" ~/Pictures              # search a folder
picrg -i -C 2 "error" ~/Pictures      # ignore case, show 2 lines above and below
picrg -l "INV-\d+" ~/receipts         # regex, print file names only
picrg "" photo.png                    # print all the text in one image
picrg --json "error" ~/Pictures       # one JSON object per match, with its position
picrg --unsure ~/Pictures             # images with no text, or text it couldn't read
```

Exit codes are 0 for found, 1 for nothing found and 2 for an error. picrg skips hidden and gitignored files, and reads PNG, JPEG, WebP, BMP, GIF and TIFF.

The usual rg flags work: `-i -S -w -F -e -l -c -n -m -A -B -C -g --hidden --no-ignore`. Run `picrg --help` for the rest.

## Use it with AI agents

```sh
picrg --setup
```

This adds a short guide that tells your agent when to use picrg and when to just open the image. It works with Claude Code, Codex, Gemini CLI, Copilot CLI and OpenCode. It shows you which files it will write and asks first.

I gave Claude Sonnet a folder of 24 made-up screenshots and asked which one showed a database connection problem. I ran it twice each way. Without picrg it opened all 24 images. With picrg it opened one, and got the same answer.

If your AI app can't run commands, add picrg as an MCP server:

```json
{ "mcpServers": { "picrg": { "command": "picrg", "args": ["--mcp"] } } }
```

## What it gets wrong

OCR makes mistakes, so a missing match doesn't prove the text isn't there.

- It adds stray spaces. picrg allows for them next to symbols, so `foo(x);` finds `foo(x) ;`, and inside longer words, so `reverted` finds `rever ted`. Two stray spaces in one word still hide it.
- It mixes up lookalikes such as `O` and `0`.
- It reads English and other Latin-script languages only.
- It can't read a page that is sideways or upside down, unless the photo has a rotation tag.

## Where the text is saved

In `~/.cache/picrg`, or `$XDG_CACHE_HOME/picrg` if you set that. It holds the text of every image you've searched, so treat it like the images themselves. Delete the folder to start over.

## Credits

The OCR models are [sumoOCR tiny](https://github.com/docsumo/sumoOCR-tiny) by Docsumo, based on PaddleOCR. Both are Apache-2.0, and [models/NOTICE](models/NOTICE) lists my changes. [picgrep](https://github.com/sunmodza/picgrep) gave me the idea. It also finds objects and layouts, so try it if text isn't enough.

picrg itself is MIT.
