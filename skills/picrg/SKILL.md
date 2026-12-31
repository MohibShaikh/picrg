---
name: picrg
description: Search the text inside images, and view many images as one, with the picrg command. Use when looking for words in screenshots, photos, scans or receipts, when you don't know which image contains something, or before opening more than two or three images, including your own test screenshots.
---

# Search text in images

Find the right image with `picrg`, then open only that one. Reading every image
yourself is slow and fills your context.

```sh
picrg "connection refused" ~/Pictures      # which image says this, and the line
picrg -l "invoice" ~/Documents             # image names only
picrg -C 2 "error" shots/                  # with 2 lines above and below
picrg "" shots/login.png                   # all the text in one image
picrg --json "Submit" shots/               # with each match's position in pixels
picrg "" --newest 1 ~/Pictures             # text of the latest screenshot
```

Patterns are regular expressions. Lowercase also finds capitals. `-i -s -F -w -l
-c -n -g -e -m -A -B -C` work as in `rg`. Exit codes are 0 found, 1 nothing found, 2 error.

## Looking at several images

Don't open them one by one. Make one numbered picture and open that:

```sh
picrg "" shots/ --newest 12 --sheet sheet.png   # every image, no text needed, instant
picrg "invoice" ~/Documents --sheet found.png   # only the images that match
picrg "error" shots/ --crop close.png           # just the matching parts, full size
```

It prints which number is which file. When one picture isn't enough it adds pages,
such as `sheet-2.png`, and says which numbers are on each. Use `--sheet` to judge how things look and `--crop` to
read small text. Then open an original only if the picture leaves a doubt. Save
it outside the repository or delete it afterwards.

## When not to use it

If you already know which image matters, just open it. The same goes for
questions about what a picture shows (objects, layout, colours, charts): picrg
only knows its words.

## The first search is slow

picrg reads each image once, then remembers it. For a folder with hundreds of
images, allow a few minutes or run it in the background. If it gets stopped, run
the same command again: it continues where it left off.

## When nothing is found

That doesn't prove the text isn't there. Before saying so:

1. Try a shorter or looser pattern. OCR mixes up lookalikes, so try `[O0]` or
   `[l1I]`, or a different word that should be nearby.
2. Hidden and gitignored folders are skipped, which often includes test
   screenshots. Add `--hidden --no-ignore`.
3. `picrg --unsure <folder>` lists images it couldn't read fully. Open the likely
   ones yourself.

It reads English and other Latin-script languages only. Before you quote exact
text such as a number, code or key, open the image and check it.
