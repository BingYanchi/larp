# Live display and camera settings

Based on `enhance/1.2.3`, with the weather and screen-effect implementations from `enhance/v1.3.1-rc.4`.

| F10 setting | Application while the title runs |
| --- | --- |
| Weather fix | The next weather update; enabling starts a new observation window for stale script locks. The sky still follows the game's gradual schedule. See [weather.md](weather.md). |
| HDR10 output / peak brightness | At the next native render reset. The checked display hook refreshes the title's cached HDR capability bit and luminance values before renderer resources are rebuilt; DXGI color space is refreshed even for unchanged back-buffer sizes/formats. Windows HDR must already be available. |
| HDR paper white | At the next presentation, for the SDR UI/HUD planes. |
| Vignette / film grain / lens flares | The next post-processing build; restoring an effect restores the title's values, including requested vignettes. Grain and flares remain experimental. |
| Driving camera auto-center | The next camera update. On / Auto / Off updates the running controls store and `controls.ini` together, including when On was selected at startup. |

Weather, effects, and native HDR display refresh use checked hooks for game build 1.0.2.1. Hooks are placed before title threads start, including while their option is disabled. Unsupported builds keep the existing startup HDR behavior; the menu reports a restart requirement when the checked HDR hooks are unavailable.

Environment overrides retain precedence over menu values. HDR values are clamped and non-finite values ignored. No translated shaders, shader cache keys, or native PSO blob scoping are changed.

Regression coverage includes menu persistence and repeated off/on/default transitions, native HDR field preservation and calibration changes, and changes arriving during a pending render reset. Visual correctness, actual display HDR output, and weather changes over time still require in-game hardware verification.

Validation on this branch: 722 tests passed and 31 were ignored with a single test thread; the native Windows PSO scoping regression passed. The diagnostics workspace check and Release build passed. The default parallel test run failed in the unchanged host meter counter test; its serial run passed. The installed Series S launcher reached player selection without the startup access violation, and closing the test window returned exit 0 with stderr merged and removed. Gameplay visual effects and actual HDR display output remain unverified.

Startup HDR settings are consumed by normal native display initialization and do not request a render reset. Change tracking begins after output enumeration, so the first reset is reserved for a later menu edit. This prevents callbacks from rebuilding resources before those resources exist.
