![Fastrap: change how Roblox looks, sounds, runs and starts](assets/readme/banner.webp)

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20and%2011-3a3f4a?style=flat-square&labelColor=1b1d22" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/languages-11-3a3f4a?style=flat-square&labelColor=1b1d22" alt="11 languages">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3a3f4a?style=flat-square&labelColor=1b1d22" alt="MIT license"></a>
</p>

A fast, light settings app for Roblox. Pick something, see it in the live preview, and undo it whenever you like.

![Choosing a sky, with a live preview](assets/readme/settings.webp)

- **Pick a performance profile on Home.** Balanced, High FPS and Quality leave the frame rate to Roblox. Only Power saving sets a limit of 60 FPS. **Restore my settings** brings back the values you had before your first switch.
- **Go back in one press.** Rejoin your last server, choose any available server in the same game, or copy a link for a friend. Server history and play time are optional.
- **Dress up Roblox.** Fold pairs black-and-white game artwork with solid monochrome icons, including the selected page, chat and voice controls. Pick **Monochrome** under **Icon colors** to use the same treatment with other looks.
- **Make it yours.** Crosshairs, cursors, skies, fonts, emoji, sounds and mod packs.
- **Run it your way.** Set the FPS limit and graphics quality. Under **FastFlags**, search by name or effect, then pick a value for the next launch. **Your flags** keeps manual editing, JSON import and export, and marks flags Roblox ignores.
- **See what's going on.** An overlay with FPS, ping and your server's city, plus a speed report for each game.
- **Find a server.** Open **Activity** to compare servers by player count and ping, see games you played, or check speed reports. You can also search for each tool by name.
- **Start in style.** Seven launch screens, and it works with Play on roblox.com.

## Safe with your account

Fastrap never reads your login or cookies. It puts nothing into Roblox and never reads its memory: Windows counts the frames, and the overlay and the loading screen are windows on top.

## Get it

See the [GitHub releases](https://github.com/youshouldcommit/Fastrap/releases) for Windows 10 or 11 (64-bit). Fastrap is unsigned. If Windows Security quarantines a file, leave it in quarantine.

On the first start, you can bring your settings over from Fishstrap or Bloxstrap.

### Fastrap updates

Starting with 1.3.1, Fastrap checks for new stable versions while the settings window is open. Choose **View on GitHub** to read the release notes and decide whether to download the update yourself. Fastrap never downloads or installs its own updates.

Dismiss the notice to skip that version. Under **General**, you can turn off **Fastrap update notices** or use **Check for Fastrap updates** at any time, even for a version you dismissed. Roblox updates have their own settings.

To build it yourself, install [Rust](https://rustup.rs) and run `powershell -File tools\release.ps1`. Keep the version in the Windows download's filename when publishing. Older launchers automatically install release assets named exactly `Fastrap.exe`.

<details>
<summary>How to compare profiles</summary>

Choose a profile before starting Roblox. Each profile sets the graphics level and optimization preference and clears any forced rendering level so Roblox can use the slider. Switching away from Power saving removes Fastrap's FPS override. Roblox and your graphics driver can still limit the frame rate. For a custom limit, set **FPS limit** after choosing a profile.

Turn on **Measure how games run** in **Speed reports**. Compare the same game at the same window size, camera angle and server when possible. Play for at least a minute with Roblox in front. Check both average FPS and the 1% low for slow frames.

</details>

<details>
<summary>When other programs compete with Roblox for CPU time</summary>

Search for **Priority** in Fastrap, select **Adaptive**, then launch Roblox. This works independently of the Home profiles. Your graphics quality, FastFlags and FPS limit stay the same.

With Roblox in front, Fastrap samples CPU use about once a second. After two consecutive readings at or above 85%, it asks Windows to move that Roblox process from **Normal** to **Above normal**. It restores **Normal** when you switch away, after three readings at or below 70%, or when the companion shuts down normally. It leaves other priority choices alone. If Windows refuses the change, Fastrap logs the failure and stops trying for that launch.

This can help when other tasks are competing for CPU time. Those tasks may run more slowly. It won't lift an FPS cap or increase GPU capacity. To compare, play the same scene with **Normal** and **Adaptive**, keeping graphics, window size and other apps the same. Compare average FPS and 1% low in **Speed reports**.

All profiles benefit from lower overhead in Fastrap itself. The overlay reuses its drawing surface and only updates when something visible changes. Hiding it with F8 still allows speed reports to run if you enabled them.

</details>

<details>
<summary>Good to know about the overlay</summary>

- Windows only lets some accounts count frames. If yours is not one of them, the Overlay page has a button for it.
- With Vulkan or OpenGL, Windows may not count any.
- Ping is measured to Roblox's data center, so Roblox's own number is a little higher.

</details>

## Credits

Written from scratch, with ideas from [Fishstrap](https://github.com/fishstrap/fishstrap) and [Bloxstrap](https://github.com/bloxstraplabs/bloxstrap). Made with [Slint](https://slint.dev), [Natural Earth](https://www.naturalearthdata.com) and [ipinfo.io](https://ipinfo.io). Every library is in [THIRD-PARTY.md](THIRD-PARTY.md).

[MIT license](LICENSE). Not made by Roblox or connected with it.
