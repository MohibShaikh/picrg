<div align="center">

<img src="assets/magpic.png" width="640" alt="picrg's welcome screen: a pixel-art magpie with a gold monocle, carrying a photo">

# picrg

**Find any screenshot by the words in it.** Like ripgrep, for images.

[![CI](https://github.com/MohibShaikh/picrg/actions/workflows/ci.yml/badge.svg)](https://github.com/MohibShaikh/picrg/actions/workflows/ci.yml)

<img src="assets/demo.gif" alt="Twelve screenshots in a folder. Searching for connection refused picks out the three that contain it, and one opens with the line highlighted.">

<sub>The screenshots are made up. The matches and their positions are picrg's real output.</sub>

</div>

You remember a screenshot said "connection refused" but not which one it was. Now you can search for it:

```sh
npm install -g picrg-cli
picrg "connection refused" ~/Pictures
```

| 435 images | Time |
|---|---|
| First search, reads every image | 49 s |
| Every search after that | 0.02 s |

I measured that on a 2017 laptop CPU (i7-8650U) with no GPU.

- **Private.** Everything runs on your machine. The OCR models are inside the program, so it never needs the network.
- **One file.** No Python, no server, nothing to set up.
- **Works like rg.** It has the same `path:line` output, exit codes and common flags.
- **Made for AI agents too.** They can find the right screenshot without opening every one.

## Install

```sh
npm install -g picrg-cli
```

or `cargo install picrg`, or download it from [Releases](https://github.com/MohibShaikh/picrg/releases).

It runs on Macs with Apple silicon, Linux (x64 and arm64, glibc 2.39 or newer, such as Ubuntu 24.04) and Windows x64. The first search is slower on a Mac, which uses a different engine to run the models.

## Use

```sh
picrg "error"                    # search this folder
picrg "error" ~/Pictures         # search another folder
picrg "" photo.png               # print all the text in one image
picrg "" --newest 1 ~/Pictures   # print the text of your latest screenshot
```

Lowercase also finds capitals, so `error` finds `Error`.

To look at many images at once, put them in one numbered picture:

```sh
picrg "error" shots/ --sheet found.png          # every image that matches
picrg "error" shots/ --crop close.png           # only the matching parts, at full size
picrg "" shots/ --newest 12 --sheet recent.png  # your 12 newest, without reading any text
```

picrg prints which number is which file, and adds pages such as `found-2.png` when one is full. It won't save over an image it didn't make.

<details>
<summary>More options, for scripts and regex</summary>

```sh
picrg -l "INV-\d+" ~/receipts    # regular expression, print file names only
picrg -F "foo(x)" shots/         # plain text, for searches with symbols
picrg -C 2 "error" shots/        # show 2 lines above and below
picrg --json "error" shots/      # one JSON object per match, with its position
picrg --unsure shots/            # images with no text, or text it couldn't read
```

The usual rg flags work too: `-i -s -w -e -c -n -m -A -B -g --hidden --no-ignore`. `picrg --help` explains them all.

Exit codes are 0 for found, 1 for nothing found and 2 for an error. picrg skips hidden and gitignored files, and reads PNG, JPEG, WebP, BMP, GIF and TIFF.

</details>

## Use it with AI agents

```sh
picrg --setup
```

This adds a short guide that tells your agent when to use picrg and when to just open the image. It works with Claude Code, Codex, Antigravity, Gemini CLI, Copilot CLI and OpenCode. It shows you which files it will write and asks first.

I gave Claude Sonnet a folder of 24 made-up screenshots and asked which one showed a database connection problem. I ran it twice each way. Without picrg it opened all 24 images. With picrg it opened one, and got the same answer.

If your AI app can't run commands, add picrg as an MCP server:

```json
{ "mcpServers": { "picrg": { "command": "picrg", "args": ["--mcp"] } } }
```

## Compared with picgrep and Tesseract

| 60 screenshots, 1,080 lines | picrg | picgrep 0.3.4 | Tesseract 5.5 |
|---|---|---|---|
| First read | 11.5 s | 59 s | 21 s |
| Lines read perfectly | 99.4% | 98.7% | 98.0% |

I generated the screenshots, so they are cleaner than real ones. All three ran on the laptop above, picgrep and Tesseract in Docker. picgrep also finds objects, layouts and similar photos. picrg only finds text.

## What it gets wrong

OCR makes mistakes, so a missing match doesn't prove the text isn't there.

- It adds stray spaces. picrg allows for them next to symbols, so `foo(x);` finds `foo(x) ;`, and inside longer words, so `reverted` finds `rever ted`. Two stray spaces in one word still hide it.
- It mixes up lookalikes such as `O` and `0`.
- It reads English and other Latin-script languages only.
- It can't read a page that is sideways or upside down, unless the photo has a rotation tag.

## Where the text is saved

In `~/.cache/picrg`, or `$XDG_CACHE_HOME/picrg` if you set that. It holds the text of every image you've searched, so treat it like the images themselves. Delete the folder to start over.

picrg recognises an image by its contents, so it doesn't read one again after you rename, move or copy it. When it reads new images, it also forgets the ones you deleted from that folder. Several agents can search at the same time.

## Credits

The OCR models are [sumoOCR tiny](https://github.com/docsumo/sumoOCR-tiny) by Docsumo, based on PaddleOCR. Both are Apache-2.0, and [models/NOTICE](models/NOTICE) lists my changes. [picgrep](https://github.com/sunmodza/picgrep) gave me the idea.

picrg itself is MIT.
