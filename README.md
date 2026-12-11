# xtesync

GUI tool for syncing and optimizing ebooks to e-reader devices: OPDS catalog
browsing and device discovery, with an image pipeline (downscale, grayscale,
dither, quantize, contrast) that converts EPUB/FB2 books into device-friendly
EPUBs. Ships an `xteconvert` headless CLI that runs the same pipeline.

# Usage

Configure opds server in settings and then the flow is simple:
1. Find books in the opds browser, select them and download to staging
2. Convert/optimize books in staging
3. Upload them to your device

[Imgur](https://imgur.com/2WRpzN7)

## License

MIT — see [LICENSE](LICENSE).
