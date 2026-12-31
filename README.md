# picrg

ripgrep for the text inside your images.

![picrg's welcome screen, with a magpie carrying a photo](https://raw.githubusercontent.com/MohibShaikh/picrg/main/assets/magpic.png)

You remember a screenshot said "connection refused" but not which one it was. Search for it:

```sh
picrg -i "connection refused" ~/Pictures
```

![Search results grouped by image, with matches in red](https://raw.githubusercontent.com/MohibShaikh/picrg/main/assets/results.png)

The first search reads every image and saves the text. Later searches only look at the saved text. On my 2017 laptop CPU (i7-8650U), 434 images took 64 seconds the first time and about 40 ms after that.

Everything runs on your machine. The OCR models are inside the program, so it never needs the network.

## Install

```sh
cargo install picrg
```

Or download a build from [Releases](https://github.com/MohibShaikh/picrg/releases).

## Use

```sh
picrg "error" ~/Pictures              # search a folder
picrg -i -C 2 "error" ~/Pictures      # ignore case, show 2 lines above and below
picrg -l "INV-\d+" ~/receipts         # regex, print file names only
picrg "" photo.png                    # print all the text in one image
picrg --json "error" ~/Pictures       # one JSON object per match, with its position
picrg --unsure ~/Pictures             # images with no text, or text it couldn't read
```

Piped output is `path:line` and the exit codes match rg: 0 found, 1 nothing found, 2 error. Scripts and coding agents can use it the same way they use rg.

picrg skips hidden and gitignored files, and reads PNG, JPEG, WebP, BMP, GIF and TIFF.

## What it gets wrong

OCR makes mistakes, so a missing match doesn't prove the text isn't there.

- It adds stray spaces. picrg ignores them next to symbols, so `foo(x);` finds `foo(x) ;`. A word split in two, like `rever ted`, still gets missed.
- It mixes up lookalikes such as `O` and `0`.
- It reads English and other Latin-script languages only.
- It can't read a page that is sideways or upside down, unless the photo has a rotation tag.

## Where the text is saved

In `~/.cache/picrg`, or `$XDG_CACHE_HOME/picrg` if you set that. It holds the text of every image you've searched, so treat it like the images themselves. Delete the folder to start over.

## Credits

The OCR models are [sumoOCR tiny](https://github.com/docsumo/sumoOCR-tiny) by Docsumo, based on PaddleOCR. Both are Apache-2.0, and [models/NOTICE](models/NOTICE) lists my changes. [picgrep](https://github.com/sunmodza/picgrep) gave me the idea. It also finds objects and layouts, so try it if text isn't enough.

picrg itself is MIT.
