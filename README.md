![Fastrap: change how Roblox looks, sounds, runs and starts](assets/readme/banner.webp)

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20and%2011-3a3f4a?style=flat-square&labelColor=1b1d22" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/languages-11-3a3f4a?style=flat-square&labelColor=1b1d22" alt="11 languages">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3a3f4a?style=flat-square&labelColor=1b1d22" alt="MIT license"></a>
</p>

A fast, light settings app for Roblox. Pick something, see it in the live preview, and undo it whenever you like.

![The cursor and sky page with a live preview](assets/readme/cursor-and-sky.webp)

- **Make it yours.** Cursors, skies, fonts, emoji, sounds and mod packs.
- **Run it your way.** Frame cap, graphics and FastFlags. Each flag says whether Roblox still listens to it.
- **See what's going on.** An overlay with FPS, ping and your server's city, plus a speed report for each game.
- **Find a server.** Compare players and ping, then join the one you want.
- **Start in style.** Seven launch screens, and it works with Play on roblox.com.

## Safe with your account

Fastrap never reads your login or cookies. It puts nothing into Roblox and never reads its memory: Windows counts the frames, and the overlay is a window on top.

## Get it

There is no download yet. With [Rust](https://rustup.rs) installed, build it yourself:

```powershell
powershell -File tools\release.ps1   # writes dist\Fastrap.exe
```

On the first start it can bring your settings over from Fishstrap or Bloxstrap.

<details>
<summary>Good to know about the overlay</summary>

- Windows only lets some accounts count frames. If yours is not one of them, the Overlay page has a button for it.
- With Vulkan or OpenGL, Windows may not count any.
- Ping is measured to Roblox's data center, so Roblox's own number is a little higher.

</details>

## Credits

Written from scratch, with ideas from [Fishstrap](https://github.com/fishstrap/fishstrap) and [Bloxstrap](https://github.com/bloxstraplabs/bloxstrap). Made with [Slint](https://slint.dev), [Natural Earth](https://www.naturalearthdata.com) and [ipinfo.io](https://ipinfo.io). Every library is in [THIRD-PARTY.md](THIRD-PARTY.md).

[MIT license](LICENSE). Not made by Roblox or connected with it.
