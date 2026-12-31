![Fastrap: change how Roblox looks, sounds, runs and starts](assets/readme/banner.webp)

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20and%2011-3a3f4a?style=flat-square&labelColor=1b1d22" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/languages-11-3a3f4a?style=flat-square&labelColor=1b1d22" alt="11 languages">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3a3f4a?style=flat-square&labelColor=1b1d22" alt="MIT license"></a>
</p>

A fast, light settings app for Roblox. Pick something, see it in the live preview, and undo it whenever you like.

![Choosing a sky, with a live preview](assets/readme/settings.webp)

- **Pick a performance profile on Home.** Balanced, High FPS and Quality leave the frame rate to Roblox. Only Power saving sets a limit of 60 FPS. **Restore my settings** brings back the values you had before your first switch.
- **Try 600 FPS at your current graphics quality.** Use the separate button on Home to raise just the frame limit. You can bring your old limit back with one click.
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
<summary>Raise the FPS limit without lowering graphics quality</summary>

On **Home**, choose **Try 600 FPS**, then relaunch Roblox. The button changes the same FPS limit you can edit under Graphics. It leaves resolution, graphics level, anti-aliasing, textures and the renderer alone. The **High FPS** profile also changes the graphics level, so leave your profile as it is if you want to keep your current picture.

- **Near your FPS limit** appears when the last game averaged within 3% of the current Fastrap limit for at least a minute of measured play. A higher limit can help when the PC has room to draw more frames. It can also use more power and generate heat.
- **Restore** returns to your previous limit or Auto, even after you close and reopen Fastrap. Editing the limit yourself or switching profiles replaces the shortcut's choice. The shortcut stays hidden in Power saving and when you already have a limit of 600 FPS or higher.
- Compare the same game and scene. Check both average FPS and **1% low**. If the average goes up but slow frames feel worse, restore the previous limit. A higher FPS limit cannot increase the refresh rate of your display.

</details>

<details>
<summary>How to compare profiles</summary>

Choose a profile before starting Roblox. Each profile sets the graphics level and optimization preference and clears any forced rendering level so Roblox can use the slider. Switching away from Power saving removes Fastrap's FPS override. Roblox and your graphics driver can still limit the frame rate. For a custom limit, set **FPS limit** after choosing a profile.

Turn on **Measure how games run** in **Speed reports**. Compare the same game at the same window size, camera angle and server when possible. Play for at least a minute with Roblox in front. Check both average FPS and the 1% low for slow frames.

Keep the FPS limit the same for both runs. When the recorded limits differ, the report shows both readings with **FPS limit changed** and skips the speed verdict.

For a separate maximum-throughput benchmark, request 9,999 FPS in an isolated player for both the baseline and the change. Keep graphics quality fixed, repeat in reverse order and discard samples that lose focus. Check the recorded settings and frame times for any lower ceiling. Restore the original settings afterward. Fastrap’s in-game tests leave your everyday limit alone.

</details>

<details>
<summary>Compare Direct3D 11 and Vulkan at the same graphics quality</summary>

Turn on **Renderer test** on Home or under **Graphics → Quality**. Use a direct game link, Play on the Roblox website, or a recent server in Fastrap. Opening just the Roblox app keeps your normal renderer because the next game isn't known yet. Close the game between visits. Fastrap never starts another test session by itself.

Play the same game in the foreground for at least a minute per visit. Keep the scene and other apps similar. Fastrap tries your preferred renderer first (Direct3D 11 for Auto), then the other one. If the first comparison looks promising, it repeats in reverse order. It changes only the renderer preference for that launch. Your resolution, FPS limit, anti-aliasing, texture choices and graphics level stay as you set them.

- Both comparisons must show at least 5% higher average FPS with no more than a 5% drop in the 1% low, or at least 10% higher 1% lows with no more than a 1% drop in average FPS.
- The test checks which renderer Roblox loaded. A fallback, missing readings or a different GPU, render size or CPU test result stops the comparison. Check the last run on Home or in **Activity → Speed reports**. Graphics drivers, scene changes and background work can still affect the result.
- The test needs **Use FastFlags**, **Know which game is running**, **Measure how games run** and either recent servers or play history. It respects an explicit OpenGL choice. With only recent servers enabled, the result lasts while the visit is remembered.
- Turn off **Renderer test** to use your saved renderer on the next launch. A different game, Roblox version or launch setup gets its own comparison.

</details>

<details>
<summary>Let Fastrap test CPU cores while you play</summary>

Turn on **CPU core test** in **Graphics → Quality** before launching Roblox. It starts off. Keep **Know which game is running** on and allow Windows to count FPS. You can leave the overlay and saved reports off.

Fastrap tests whether Roblox runs faster with a different mix of CPU cores. It uses [Windows CPU Sets](https://learn.microsoft.com/en-us/windows/win32/procthread/cpu-sets) on the verified player process for this visit. Your graphics, frame limit, FastFlags and other programs stay the same.

- Fastrap needs at least four physical cores available to Roblox and a different layout to try. On a four-core, eight-thread CPU it tests one thread per core. On a four-core, four-thread CPU with identical cores it leaves scheduling to Windows. It skips existing CPU set preferences, reserved CPUs and systems with multiple processor groups or NUMA nodes.
- On hybrid CPUs with at least four fast cores, Fastrap tests the fast cores alone. If both layouts are available, it can try all their threads or one thread per fast core. If the first comparison is inconclusive, the other layout gets a fresh comparison against Windows. With fewer than four fast cores, the test keeps all physical cores available and can try one thread per core.
- After a warm-up, each sample lasts ten seconds. If Windows delivers only 100–199 frames in the first ten seconds, Fastrap uses twenty seconds per sample for that comparison. Each sample needs at least 200 frames. A sharp slowdown or missing frame data ends the test and restores Windows scheduling.
- Fastrap checks a promising result again in reverse order. Both comparisons must show at least 5% higher FPS with no more than a 5% drop in the 1% low, or at least a 10% better 1% low with no more than a 1% drop in FPS.
- One pause can distort a short test. Fastrap repeats the calculation without the longest frame in each sample and only keeps a benefit that passes both checks. Speed reports still include every measured frame.
- Switching away clears the preference and discards a partial test. A completed choice applies only while that game is in front. Leaving the game or turning off the switch clears the preference. If another program chooses CPU sets, Fastrap respects its choice.

To see the result, turn on play history and **Measure how games run**, then check **Activity → Speed reports** after playing for at least a minute. The CPU result describes your last measured visit. The FPS figures summarize all measured visits. Results depend on the game, scene and hardware.

</details>

<details>
<summary>When other programs compete with Roblox for CPU time</summary>

Search for **Priority** in Fastrap, select **Adaptive**, then launch Roblox. This works independently of the Home profiles. Your graphics quality, FastFlags and FPS limit stay the same.

With Roblox in front, Fastrap samples CPU use about once a second. After two consecutive readings at or above 85%, it asks Windows to move that Roblox process from **Normal** to **Above normal**. It restores **Normal** when you switch away, after three readings at or below 70%, or when the companion shuts down normally. It leaves other priority choices alone. If Windows refuses the change, Fastrap logs the failure and stops trying for that launch.

This can help when other tasks are competing for CPU time. Those tasks may run more slowly. It won't lift an FPS cap or increase GPU capacity. To compare, play the same scene with **Normal** and **Adaptive**, keeping graphics, window size and other apps the same. Compare average FPS and 1% low in **Speed reports**.

</details>

<details>
<summary>Good to know about the overlay</summary>

Search for **Overlay mode** to choose where and when to see stats. Changing the mode keeps your graphics quality and FPS limit intact.

- **Follow profile** uses **On demand** for High FPS and **Over the game** for other profiles and custom settings.
- **On demand** keeps counting in the background without drawing over the game. Press **F8** to see the latest reading from before the overlay appeared. It stays still for six seconds. Press the key again to dismiss it early. Switching away or joining another server clears it.
- **Second screen** puts live stats on a display the game doesn't touch, clear of the taskbar. If no separate display is available, stats appear over the game.
- **Over the game** shows live stats in the usual position. In either live mode, **F8** hides or shows them.

You can change the key in **Overlay**. If the key is off or unavailable, On demand falls back to live stats over the game. Speed reports continue while stats are hidden if you have them enabled. How much keeping the overlay off the game helps depends on your PC and the game.

- Windows only lets some accounts count frames. If yours is not one of them, the Overlay page has a button for it.
- With Vulkan or OpenGL, Windows may not count any.
- Ping is measured to Roblox's data center, so Roblox's own number is a little higher.

</details>

## Credits

Written from scratch, with ideas from [Fishstrap](https://github.com/fishstrap/fishstrap) and [Bloxstrap](https://github.com/bloxstraplabs/bloxstrap). Made with [Slint](https://slint.dev), [Natural Earth](https://www.naturalearthdata.com) and [ipinfo.io](https://ipinfo.io). Every library is in [THIRD-PARTY.md](THIRD-PARTY.md).

[MIT license](LICENSE). Not made by Roblox or connected with it.
