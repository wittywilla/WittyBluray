# WittyBluray

Blu-ray images and folders, played with their own menus, chapters and subtitles, including 4K, HDR and 3D discs.

- A disc's page: the film first, then bonus material, the disc's menus, and why this playlist is the film.
- An administrator can name playlists and chapters, and choose another film than the engine's pick.
- The module reads the disc itself and never decrypts anything: an encrypted disc is refused.
- Discs with Java (BD-J) menus play them on Linux x64 servers and Macs with Apple silicon, in a closed room the server makes. An administrator can turn that off. The Java they need comes with the module.

Log topics: `nav` (Navigation: every step the Blu-ray navigator takes), `menus` (Menus and buttons: each menu read from
the disc, and each button pressed) and `bdj` (Java menus: what a disc's Java program prints and asks the player to do).
