# WittyBluray

WittyBluray plays Blu-ray images and `BDMV` folders in WittyMediaServer, with their menus. It is a module of [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer).

Its Rust version is being made. It is untested, so do not rely on it yet.

AACS-encrypted discs are refused with a plain message, and BD+ is not run. Nothing is decrypted, and no media comes with it.

## Licence

GNU Affero General Public License v3.0 or later. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

<!-- witty -->
## Releases

A `v<version>` tag that matches `witty.json` builds the packages, signs them and publishes a release
(`.github/workflows/release.yml`). The *withdraw* workflow on the *Actions* tab takes a version
back, and *build* there makes testing or nightly packages to try, unsigned and unpublished.
<!-- /witty -->
