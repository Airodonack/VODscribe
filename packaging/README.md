# Packaging

For those who package VODscribe beyond the .deb and .rpm that Tauri's bundler makes.

- [`aur`](aur): `vodscribe-bin` for Arch Linux, made from the released .deb. Not published.

`node scripts/check-linux-packages.mjs` checks these files against the rest of the repository; the Checks workflow runs it.

## Turning the app's updates off

The released program offers its own updates and installs them itself, with `dpkg` or `rpm` on Linux. A package that something else updates turns that off by adding one file, `updates-from`, to the app's folder:

```sh
echo 'the AUR' > "$pkgdir/usr/lib/vodscribe/updates-from"
```

While it's there, the app never looks for updates or offers one, and Settings › Updates shows the file's first line: "This copy gets its updates from the AUR, so VODscribe doesn't check for them." The screen for a library that needs a newer version sends people there too. One that's empty or can't be read works too, and says "from your package manager".

The folder is `lib/vodscribe` beside the `bin` the program is in. VODscribe reads the file from 0.7.4 on. The video downloader is VODscribe's own copy, and still updates from Settings.
