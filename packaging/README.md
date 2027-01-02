# Releases

Push a tag, and GitHub Actions does the rest:

```sh
git tag v1.2.0
git push origin v1.2.0
```

[`release.yml`](../.github/workflows/release.yml) then builds the app, creates a GitHub release
with a changelog from the commits since the last release, and updates the AUR.

| File | For |
|---|---|
| `RawPower-1.2.0-windows-x64.msi` | Windows, with an installer |
| `RawPower-1.2.0-windows-x64.zip` | Windows, portable |
| `RawPower-1.2.0-linux-x64.AppImage` | Linux, as one file |
| `RawPower-1.2.0-linux-x64.tar.gz` | Linux, portable, and for `rawpower-bin` |

- **The tag is the only source of the version.** The repository stays at 0.0.0, and
  `tools/set-version.sh` sets the version while building.
- Tags such as `v1.2.0-rc1` become a pre-release, and do not go to the AUR.
- To try the packages without a release, start the workflow by hand under Actions > Release.
  The files are then attached to the run.
- There is only a release if the Windows app starts, which
  [`test-start.ps1`](windows/test-start.ps1) checks with Direct3D 12.

## Lens database

The app contains a copy of the data of [lensfun](https://lensfun.github.io). Renew it from time to
time, so that it knows new lenses, and commit the result:

```sh
tools/update-lensfun.sh && cargo test lensfun
```

## Build the packages yourself

They are written to `.build/linux/packages` and `.build\windows\packages`:

```sh
./linux_build.sh && packaging/linux/package.sh
```

```bat
windows_build.cmd && pwsh packaging\windows\package.ps1
```

The files for Linux only run on distributions that are as new as yours, or newer. The
releases are therefore built on Ubuntu 24.04. The installer needs the .NET SDK.

If the app icon changes, run `packaging/windows/images.sh` to renew the images of the installer.

## AUR

- [`rawpower`](aur/rawpower/PKGBUILD) builds the app from its source.
- [`rawpower-bin`](aur/rawpower-bin/PKGBUILD) installs the files of the GitHub release.

Both are templates: change them here, not in the AUR. The release sets the version and the
checksums. The first release creates the packages.

The workflow needs the private SSH key of an AUR account, as the secret `AUR_SSH_PRIVATE_KEY`:

```sh
gh secret set AUR_SSH_PRIVATE_KEY < path/to/private-key
```

If only this part has failed, run the failed jobs again, or update a package by hand:

```sh
git clone ssh://aur@aur.archlinux.org/rawpower-bin.git ~/aur/rawpower-bin
packaging/aur/update.sh rawpower-bin 1.2.0 ~/aur/rawpower-bin
git -C ~/aur/rawpower-bin push origin HEAD:master
```
