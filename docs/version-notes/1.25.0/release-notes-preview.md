PlazCode 1.25.0: Rewritten in TypeScript, Direct Chat with your own API key, Studio Dock, new AI sites, Hyper look and 64 bug fixes

✨ **PlazCode 1.25.0**
***A big update: PlazCode is now fully written in TypeScript, with a new Direct Chat, Studio Dock, four new AI sites, a Hyper look, an experimental DeepSeek Anti-Ban Shield and 64 bug fixes.***

***✨ What's new***
- **Rewritten in TypeScript:** the whole extension (every AI site, the command reader and the PlazCode bar) is now written in strict TypeScript. It behaves the same, but mistakes are caught before they reach you and future fixes are safer and faster.
- **Direct Chat:** a new in-app Chat page where you chat with your own API key, with a manager for your models and keys. It follows the original PlazCode Studio look.
- **Direct Chat controls:** Stop works instantly. /compact shrinks a long chat. You can paste or drop images and videos. A notice appears when you switch modes. Typing "yes" approves a plan in Plan Mode.
- **Direct Chat tools:** it can use Blender, Figma, Godot, Unity and Blockbench, and Roblox mode only works while Studio is connected. The AI is stopped from claiming things it did not do.
- **Ask PlazCode:** can now answer with your own API model, including pictures, your tabs and your screen.
- **Studio Dock:** a small floating window with a global hotkey that shows what the AI is doing live, what it is writing, and lets you approve a plan from the bar.
- **PlazCode Desktop MCP server:** other AI apps can now connect to PlazCode's desktop tools.
- **New AI sites:** Grok, Google AI Studio, Mistral (Work mode) and WorkBuddy. Vani AI support is removed, and Mistral's Code mode is gone.
- **Skills:** a new three-pane Skills workbench, a wider editor, a simpler Skill Check for beginners, automatic skills, and drag-and-drop of folders into the chat.
- **Workshop:** a new page for sharing skills, backed by an online registry, with ratings and stars. Built-in and already added skills no longer show an Install button.
- **Accounts:** every user gets a user ID. The owner is tied to that ID instead of a username. Owners can grant access, ban users (a banned user is locked out) and see a banned tab. Names are filtered, and non-owners see less of other people's info.
- **Faster and cheaper:** tool results are shortened automatically to save tokens, files can be read in bulk and in parallel, a task list tracks progress, and helpers have time limits so nothing hangs.
- **Settings sync across browsers:** app and extension settings now follow you across several browsers. The Start button label and connection diagnostics are clearer.
- **New look:** Ultra is now Hyper, with a white shimmering glow across the app. New pro theme presets, a Pixel Mode and a Signal Rain background. Selected buttons and text pick a readable colour on dark themes.
- **Real logos:** the Connections page now shows the official logos of the desktop apps.
- **DeepSeek Anti-Ban Shield (experimental):** a new protection that slows and spaces out PlazCode's messages to DeepSeek so it is less likely to flag automation. It has a risk meter, short pauses when things heat up, a five-minute lock at the highest level, and a redesigned panel. It is experimental: tell us if it pauses too much or too little.
- **Smoother app:** desktop scrolling runs at 60 frames per second and pages open instantly.

***🛠️ What's fixed***
- **64 bugs fixed** across PlazCode in one big clean-up of the extension and the app.
- Direct Chat tools no longer all fail with "Task checkpoint not found"; the AI no longer retries them inside its reply.
- Freebuff: commands left as raw code blocks, a failed start and a false "not run" label are fixed, and all Freebuff links point to freebuff.com.
- Kimi: a failed start when the Thinking header leaked into the reply is fixed.
- Google AI Studio: a failed start, leaked headers and footers in replies, and an accidental Rerun click are fixed.
- Grok: a 30-second wait before PlazCode recognised replies is gone.
- WorkBuddy: the Send button now works.
- Mistral: the mode is detected correctly.
- Failed commands and tool errors are now all counted in your session stats.
- The app and extension no longer drift out of sync, and the glow pulse no longer runs forever.
- Light theme: text and button contrast fixed across the bar, popup, Update Log, Settings, Home, Tools, Memory, Skills, Docs and Terminal.
- Workshop and Skills screens: badges, stars, buttons, file pickers, the Owner Panel and the Add Model popup were tidied and aligned.

***🧪 What was checked***
- Automated tests passed on Windows, Mac and Linux. Many of the new features were tested on practice pages and test setups, and have not been tried by hand on every live AI site. Please report anything odd.
- The DeepSeek Anti-Ban Shield is experimental.
- Update the PlazCode app and the extension together (the app's updater does this).
- Windows is unsigned and Mac is not notarized, as before; your computer may ask you to confirm opening it.

***📥 How to update***
- Open PlazCode, or choose Updates → Update now.
- Manual downloads: PlazCode-1.25.0.zip for Windows, PlazCode-macOS-1.25.0.zip for Mac, PlazCode-Linux-1.25.0.tar.gz for Linux, or PlazCode-Firefox-1.25.0.zip for Firefox.
- Reload your extension and refresh your AI tabs. Firefox users: reload the temporary add-on after restarting Firefox.
- Your settings, memory and connections are kept.
