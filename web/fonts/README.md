# fonts

Noto Sans and Noto Sans Mono, variable in weight from 100 to 900, as one woff2
file each. They come from the `google/fonts` repository:

- <https://github.com/google/fonts/blob/main/ofl/notosans/NotoSans%5Bwdth,wght%5D.ttf>
- <https://github.com/google/fonts/blob/main/ofl/notosansmono/NotoSansMono%5Bwdth,wght%5D.ttf>

The width axis was pinned at 100 and each font was cut to the Latin, Greek and
Cyrillic scripts, with the punctuation and symbols a page needs:

```
U+0000-024F, U+0259, U+0300-036F, U+0370-03FF, U+0400-052F, U+1E00-1EFF,
U+1F00-1FFF, U+2000-206F, U+20A0-20CF, U+2100-214F, U+2190-21FF,
U+25A0-25FF, U+2DE0-2DFF, U+A640-A69F, U+FE2E-FE2F
```

Made with `fonttools` `varLib.instancer` and `pyftsubset --flavor=woff2`,
keeping the `wght` axis and the usual layout features. 323 KiB together.

`OFL.txt` is the licence of both, from `google/fonts`.

## SHA-256

```
b20aae5e302abd31f0b0618a2f4c6db066687b9df22511f93d2158f3340e3dff  noto-sans.woff2
80dc0e5541d5d7a8da201582dca7b78ab4f3763923aa4706b6a7736ba7da87b1  noto-sans-mono.woff2
```
