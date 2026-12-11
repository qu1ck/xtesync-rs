# xtesync

GUI tool for syncing and optimizing ebooks to e-reader devices: OPDS catalog
browsing and device discovery, with an image pipeline (downscale, grayscale,
dither, quantize, contrast) that converts EPUB/FB2 books into device-friendly
EPUBs. Ships an `xteconvert` headless CLI that runs the same pipeline.

Book optimization pipeline is ported to rust from
[epubkit](https://github.com/b1rdmania/epubkit) (MIT).

### Usage

Configure opds server in settings, select your target device and then the flow
is simple:

1. Find books in the opds browser, select them and download to staging
2. Convert/optimize books in staging
3. Upload them to your device

![img](https://i.imgur.com/2WRpzN7.png/2WRpzN7)

# xteconvert

CLI tool to optimize books, performs same conversion/optimization as xtesync.

```
usage: xteconvert [flags] file.epub | file.fb2 ...

device, default X4:
  --x4   480x800
  --x3   528x792

every pipeline step defaults to on; --no-<flag> turns it off:
  --no-images, --no-grayscale, --no-dither, --no-quantize, --no-contrast,
  --no-light-novel, --no-strip-attrs, --no-unused-css, --no-fonts,
  --no-whitespace, --no-text-cleanup, --no-normalize-quotes,
  --no-generate-cover, --no-svg-cover, --no-clean-metadata, --no-fix-toc

  --out <dir>   write outputs into <dir> (default: next to each input)
  -h, --help    this text

  fb2 input is converted to epub first, then optimized

output naming: <input stem>.opt.epub
```

# Image optimization examples

These are done with default settings. In specific cases disabling contrast boost
may be beneficial but most of the time it helps.

![img](https://i.imgur.com/yzNK9Gk.jpeg)

## License

MIT — see [LICENSE](LICENSE).
