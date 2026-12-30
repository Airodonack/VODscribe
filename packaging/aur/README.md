# Arch Linux package

`vodscribe-bin` for the AUR: the released .deb's program, laid out for Arch. Not submitted.

- `PKGBUILD`: the package.
- `.SRCINFO`: the same as the AUR reads it, written by `makepkg`.
- `LICENSE`, `REUSE.toml`: 0BSD for these files, as the AUR asks. VODscribe itself keeps its own licence.

The name ends in `-bin` because the AUR requires it of a package made from a prebuilt program whose source is available.

## What a user meets

- **Updates.** They come from the AUR, through `makepkg` or an AUR helper. The package [turns the app's own off](../README.md#turning-the-apps-updates-off), and Settings › Updates says so.
- **Setup.** With `ffmpeg` installed, setup uses it and downloads only the rest. One older than version 9 reads files only: VODscribe downloads its own the first time it needs part of a video from a site.
- **The GPU add-on.** It needs `nvidia-smi`, from `nvidia-utils`.
- **Uninstalling.** `pacman -R vodscribe-bin` removes the program. The library stays in `~/.local/share/app.vodscribe`, with the speech model and videos: delete that folder to be rid of them.

## At a release

On Arch, in this folder:

```sh
sed -i 's/^pkgver=.*/pkgver=0.7.4/; s/^pkgrel=.*/pkgrel=1/' PKGBUILD
updpkgsums                          # from pacman-contrib
makepkg --printsrcinfo > .SRCINFO
makepkg --syncdeps --install        # then start it, and play and transcribe something
namcap PKGBUILD *.pkg.tar.zst       # dependencies missing or not needed
```

Commit `PKGBUILD` and `.SRCINFO` here, then in the AUR's repository. A fix to the package alone raises `pkgrel` instead of `pkgver`.

## Submitting

Submit 0.7.4 or later: 0.7.3 doesn't read `updates-from`, so it would offer a .deb.

Read the [AUR's rules](https://wiki.archlinux.org/title/AUR_submission_guidelines) again first. It needs an AUR account and an SSH key. Commits there show their author's Git name and email for good, so set both in the clone before the first one.

```sh
git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/vodscribe-bin.git
```

Copy in every file here but this README, commit and push. Whoever submits it is its maintainer, and updates it at each release.
