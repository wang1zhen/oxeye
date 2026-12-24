#!/usr/bin/env python3
"""Writes the package files for winget, Homebrew, and the AUR.

They need the checksums of the released installers, so this runs last, on the
folder that holds them. The release workflow does it; submitting the results is
a manual step, described in docs/development.md.

usage: stores.py INSTALLER_FOLDER OUTPUT_FOLDER
"""

import hashlib
import re
import sys
from pathlib import Path

ROOT = Path(__file__).parent.parent
SITE = "https://github.com/wang1zhen/oxeye"
SUMMARY = "Lightweight image viewer and editor"
WINGET = "wang1zhen.Oxeye"
SCHEMA = "1.9.0"


def main():
    installers, out = map(Path, sys.argv[1:])
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    version = re.search(r'^version = "([^"]+)"$', manifest, re.M).group(1)
    release = f"{SITE}/releases/download/v{version}"

    def installer(system):
        name = f"oxeye-{version}-{system}"
        digest = hashlib.sha256((installers / name).read_bytes()).hexdigest()
        return f"{release}/{name}", digest

    def write(path, text):
        path = out / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")

    msi, msi_hash = installer("windows-x86_64.msi")
    folder = f"winget/manifests/w/wang1zhen/Oxeye/{version}"

    def winget(kind, suffix, body):
        schema = f"https://aka.ms/winget-manifest.{kind}.{SCHEMA}.schema.json"
        write(
            f"{folder}/{WINGET}{suffix}.yaml",
            f"# yaml-language-server: $schema={schema}\n"
            f"PackageIdentifier: {WINGET}\n"
            f"PackageVersion: {version}\n"
            f"{body}"
            f"ManifestType: {kind}\n"
            f"ManifestVersion: {SCHEMA}\n",
        )

    winget("version", "", "DefaultLocale: en-US\n")
    winget(
        "installer",
        ".installer",
        f"""\
MinimumOSVersion: 10.0.17763.0
InstallerType: wix
Scope: machine
UpgradeBehavior: install
FileExtensions: [avif, bmp, cb7, cbr, cbz, gif, ico, jpeg, jpg, oxeye-collage, png, tif, tiff, webp]
Installers:
- Architecture: x64
  InstallerUrl: {msi}
  InstallerSha256: {msi_hash.upper()}
""",
    )
    winget(
        "defaultLocale",
        ".locale.en-US",
        f"""\
PackageLocale: en-US
Publisher: wang1zhen
PublisherUrl: https://github.com/wang1zhen
PackageName: Oxeye
PackageUrl: {SITE}
License: WTFPL
LicenseUrl: {SITE}/blob/v{version}/LICENSE
ShortDescription: {SUMMARY}
Tags: [cbz, collage, comic, gif, image, image-editor, image-viewer, photo]
ReleaseNotesUrl: {SITE}/releases/tag/v{version}
""",
    )

    _, dmg_hash = installer("macos-universal.dmg")
    write(
        "homebrew/Casks/oxeye.rb",
        f"""\
cask "oxeye" do
  version "{version}"
  sha256 "{dmg_hash}"

  url "{SITE}/releases/download/v#{{version}}/oxeye-#{{version}}-macos-universal.dmg"
  name "Oxeye"
  desc "{SUMMARY}"
  homepage "{SITE}"

  depends_on macos: :monterey

  app "Oxeye.app"

  zap trash: "~/Library/Application Support/oxeye"
end
""",
    )

    _, deb_hash = installer("linux-amd64.deb")
    depends = [
        "gcc-libs",
        "glibc",
        "hicolor-icon-theme",
        "libglvnd",
        "libx11",
        "libxcb",
        "libxkbcommon",
        "libxkbcommon-x11",
        "vulkan-icd-loader",
        "wayland",
        "xdg-desktop-portal",
    ]
    source = f"{SITE}/releases/download/v$pkgver/oxeye-$pkgver-linux-amd64.deb"
    write(
        "aur/PKGBUILD",
        f"""\
# Maintainer: wang1zhen

pkgname=oxeye-bin
pkgver={version}
pkgrel=1
pkgdesc="{SUMMARY}"
arch=('x86_64')
url="{SITE}"
license=('WTFPL')
depends=({" ".join(f"'{name}'" for name in depends)})
optdepends=('noto-fonts-cjk: Chinese and Japanese text')
provides=('oxeye')
conflicts=('oxeye')
options=('!strip' '!debug')
source=("{source}")
noextract=("${{source[0]##*/}}")
sha256sums=('{deb_hash}')

package() {{
  bsdtar -xOf "$srcdir/${{source[0]##*/}}" 'data.tar.*' | bsdtar -xf - -C "$pkgdir"
  install -d "$pkgdir/usr/share/licenses/$pkgname"
  mv "$pkgdir/usr/share/doc/oxeye/copyright" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
}}
""",
    )
    file = f"oxeye-{version}-linux-amd64.deb"
    fields = [
        f"pkgdesc = {SUMMARY}",
        f"pkgver = {version}",
        "pkgrel = 1",
        f"url = {SITE}",
        "arch = x86_64",
        "license = WTFPL",
        *(f"depends = {name}" for name in depends),
        "optdepends = noto-fonts-cjk: Chinese and Japanese text",
        "provides = oxeye",
        "conflicts = oxeye",
        f"noextract = {file}",
        "options = !strip",
        "options = !debug",
        f"source = {release}/{file}",
        f"sha256sums = {deb_hash}",
    ]
    listed = "".join(f"\t{field}\n" for field in fields)
    write("aur/.SRCINFO", f"pkgbase = oxeye-bin\n{listed}\npkgname = oxeye-bin\n")


main()
