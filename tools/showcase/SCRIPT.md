# Showcase: shooting script

One idea: **you say what you want, the desktop builds itself.** A day's flow, not a feature list.
Length 90-120 s, 1920x1080 at 60 fps; plus a 30 s cut (scenes 2 and 6).

Every step below exists in the code. A step marked **(check)** depends on something the code cannot
promise (the model's choices, a VM's hardware, a key path not tried on a real take): rehearse it on the
VM first and fall back to its recovery step if it does not hold.

Three places where the storyline was adjusted to what the code really does:

- Scene 2: the agent asks its questions first (it is told to offer "Use these" / "Change something"
  chips), then proposes the workspace; the tiles land after you accept it. So the order on screen is
  sentence, Plan Strip, **Use these**, Accept, tiles.
- Scene 3: the agent writes to a calendar only when an account is connected (Settings > Calendar).
  With one, "put it in my calendar" adds a real event (`calendar_add`) that syncs to the account. With
  none, `calendar_add` is refused, so that take asks for a **reminder** and a **day note** instead.
  Both land on Home's *Month* tile. `prep.sh check` says which take applies to the machine.
- Scene 4: running tests never asks permission (the shipped OpenCode rules allow shell commands). What
  asks is the agent **looking at the screen** (`os_see_screen` is "ask"), so the permission beat is the
  screen question.

---

## The kit

| File | What it does |
|---|---|
| `prep.sh` | `backup`, `stage`, `restore`, `check`: stages the demo data and puts everything back |
| `record.sh` | `start [--audio]`, `stop`, `toggle`, `status`: a clean whole-screen recording at 60 fps |
| `SCRIPT.md` | this script |

The USB drive carries the kit as `showcase-kit/` on its OSDROP partition (`/mnt/drop` on the
machine). FAT has no exec bit, so run the scripts with `bash`, either in place or from a copy in your
home folder (keep it outside `~/showcase`, which stage uses):

```sh
cp -r /mnt/drop/showcase-kit ~/showcase-kit   # or run them in place: bash /mnt/drop/showcase-kit/prep.sh check
bash ~/showcase-kit/prep.sh backup      # saves what stage touches (~/.local/state/os-showcase/backup-<time>/)
bash ~/showcase-kit/prep.sh stage       # seeds the demo (SHOWCASE_THEME=paper|graphite|signal, default paper)
bash ~/showcase-kit/prep.sh check       # what is not ready; run it again until it says "ready."
# ... shoot ...
bash ~/showcase-kit/prep.sh restore     # puts the backup back, removes what stage made
```

What `stage` puts on the machine:

- **Home** (made with the catalog's kits through `os-mcp tool tile_kit`, on workspace "work" at fixed
  cells). A fresh Home starts with Clock, CPU and Guide on top and a Welcome note under them. Stage
  keeps the top row. It moves the Welcome note into the backup for the shoot, and restore moves it back.
  The demo tiles take its place. At 1920x1080 with the dock at size 1.0, Home has 6 columns and 4 rows
  above the dock:

  ```
  row 0   Clock 2x1     | CPU 2x1          | Guide 2x1        (the starter)
  row 1   Month 3x2               | Launch board 3x2
  row 2   (Month)                 | (Launch board)
  row 3   Groceries 2x1 | Launch week 2x1  | free
  ```

  *Month* is this month with the events and reminders ahead. *Launch board* has three columns and five
  cards, kept in the collection `showcase_board`. *Groceries* is a tick list. *Launch week* is a note.
- Calendar events this week (`~/.local/share/os/calendar.ics`, or a separate demo calendar when you
  have that file already): Design review and Coffee today, Standup from tomorrow, Poster proofs, Release day.
- `~/showcase/demo-app`: a tiny Node project; `npm test` gives 2 pass, 1 fail (the discount bug).
- `~/Videos/Showcase` (three 8 s clips) and `~/Pictures/Showcase` (three stills), made with ffmpeg's
  test sources.
- Settings: Turbo off, reduce motion off, dock size 1.0, the start theme (Paper); notifications
  cleared and Do not disturb on (when the shell runs).

---

## Pre-flight checklist

Do these on the day, in order. `prep.sh check` verifies the ones marked [auto].

1. **A demo user, if you can.** The agent searches its memory and your recent activity when it builds
   a workspace (scene 2) and may quote them on screen. A fresh user account is the cleanest; else read
   what it remembers first (Settings > Memory) and keep the takes free of personal names.
2. **Setup finished** [auto] before `prep.sh stage`, so Home's starter is in place first.
3. **Screen 1920x1080, scale 1** [auto]: Settings (Super+,) > Display.
4. **Dock size 1.0** [auto]: Settings > Appearance > Dock size (stage sets it). The Home layout above
   fits over the dock at that size.
5. **Home holds only the starter and the demo tiles** [auto]: check lists any other tile that shows on
   Home (yours, or a global one). Drag those to another workspace for the shoot.
6. **Turbo off** [auto]: Settings > Appearance > Performance: Balanced (stage sets it). Turbo removes the
   focus bloom, the shadows and the motion.
7. **Reduce motion off** [auto] (stage sets it).
8. **Notifications cleared, Do not disturb on** [auto]: the bell in the top bar > its panel: Do not
   disturb, Clear all (stage does both through the shell when it runs).
9. **Model** [auto, read only]: Settings > Agent > Models by task: set **one paid model** for both
   *Conversation* and *Workspace composer* (the composer runs scene 2's workspace turn). The shipped list
   starts on a free model; free tiers rate-limit and slow turns down mid-take. Use the same model for
   every take, and send one warm-up message after logging in (the agent starts with the first turn).
10. **Permission requests: Ask every time** [auto]: Settings > Agent permissions. With "Allow
    everything" the scene 4 permission ask never appears.
11. **Calendar take** [auto, read only]: check prints which take scene 3 uses. With an account
    connected, its own events show on the Month tile and in the clock's dropdown: hide private calendars
    in Settings > Calendar, or connect a demo account.
12. **Start theme Paper** [auto] (stage sets it; `SHOWCASE_THEME=graphite bash prep.sh stage` for another).
13. **UI language English** [auto]: the captions and prompts are English.
14. **Dictation** [auto]: Settings > Sound: dictation on, a speech model downloaded. In a VM without a
    microphone, type the scene 3 sentence instead.
15. **Neovim**: open `nvim` once before the shoot so its plugins are in place [auto].
16. **Models** (scene 5): Ollama running and one small model pulled in the Models app [auto].
17. **Fun composed**: Home's tiles are fixed and Focus has none, but Fun composes its tiles with the
    agent on entry (once a day). Visit Super+3 once before the first take so nothing composes during it.
    **(check)**
18. **No personal data on screen**: no browser, no Files on your home folder, do not open the clipboard
    history (Super+Ctrl+V) or the conversations (Super+Shift+A). Your own calendar events show on the
    Month tile and in the clock's dropdown (check says when).
19. **Clean start**: close every window (Super+W), go to Home (Super+1), pointer to a corner.
20. Laptop: plugged in.

---

## Recording

### Main: `record.sh` (clean frame, no recording dot)

```sh
bash ~/showcase-kit/record.sh start       # silent; --audio adds the desktop's sound
bash ~/showcase-kit/record.sh stop        # prints ~/Videos/showcase-<time>.mp4
```

It records the focused monitor at 60 fps with gpu-screen-recorder, else wf-recorder; a
gpu-screen-recorder that cannot start (no hardware encoder, common in VMs) hands over to wf-recorder.

Starting it without a terminal in the shot: either run it from the drop-down terminal (Super+S, type the
command, Super+S hides it again: cut the first second), or bind it to a key: Settings > Keyboard
shortcuts > Add a shortcut, kind Command, e.g. Super+Ctrl+R (free) with the command
`bash /home/<you>/showcase-kit/record.sh toggle`. **(check)** the shortcut runs it.

### Our own tools: os-snap through the shell

- Super+Shift+R opens the capture picker: press **3** (Screen), **Tab** until it says Video, **A** cycles
  the sound (Off, Mic, System), **Enter** starts. Super+Shift+R again stops. The file lands in
  `~/Videos/Recordings/Recording_<date>_<time>.mp4` and its card shows in the Island.
- From a terminal: `os-ctl rec start --geo "0,0 1920x1080" --audio off`, then `os-ctl rec stop`
  (`--audio system` for the desktop's sound). `os-ctl rec pause` / `resume` join the parts into one file.
- Caveat: while it records, the shell shows the **recording dot** (a red dot and the time, top right under
  the bar). It is in the frame. Use this path for rehearsals and B-roll, `record.sh` for the master.

### Alternative: the recorders by hand (both ship in the image)

```sh
hyprctl monitors | grep ^Monitor        # the monitor's name, e.g. DP-1

# GPU encoder; Ctrl+C stops and closes the file
gpu-screen-recorder -w DP-1 -f 60 -c mp4 -q very_high -cursor yes -o ~/Videos/showcase-take1.mp4
#   desktop sound: add  -a default_output

# CPU encoder (VMs); Ctrl+C stops
wf-recorder -o DP-1 -r 60 -c libx264 -p preset=veryfast -p crf=18 -f ~/Videos/showcase-take1.mp4
#   desktop sound: add  --audio="$(pactl get-default-sink).monitor"
```

### Editing in Cutter

Open the takes: Super+Space, type `Cutter`, Enter; Ctrl+O opens the file picker (Ctrl+click picks
several, then **Add clips**).

- Cut: I / O set marks, X clears them, S splits at the playhead, Delete removes the clip or the marked
  range, Alt+Left/Right moves a clip, Ctrl+Z undoes. J K L shuttle, Space plays.
- Speed up the agent's waits (2-4x): split around the wait (S, S), then the rate stretch tool (P) on that
  clip. **(check)** how far P stretches.
- Captions: T puts a new text over the picture; Enter edits it; arrows nudge it; Ctrl+D copies it (reuse
  one caption style for all of them).
- F: fades (the opening and the close).
- E exports: pick High quality (keys 1-4 pick, Enter exports).

Plain ffmpeg for a speed-up, if you prefer: `ffmpeg -i take.mp4 -ss 12 -to 30 -filter:v "setpts=PTS/3" -an -r 60 fast.mp4`.

---

## Scenes

Times are the final cut's. "Speed" marks the parts to play at 2-4x in the edit.

### 1. Open (0-8 s)

- **Before:** Home (Super+1), the staged tiles, no windows, pointer in a corner, Paper.
- **Do:** nothing for 3 s. Then move the pointer slowly along the top bar: the workspace cartridges
  (Home, Focus, Fun), the clock. Rest on the dock.
- **Viewer sees:** the bar and the dock, the backdrop moving behind the tiles (Clock, CPU and Guide on
  top; Month, Launch board, Groceries, Launch week under them), the workspaces.
- **Camera:** real time. Fade in from black (F in Cutter).
- **Caption (2-7 s):** *An operating system. You write, it builds.*
- **If it goes wrong:** a toast or a tile composing: stop, wait, start again. Nothing here depends on
  the agent (Home's tiles are fixed: the agent does not compose them).

### 2. A workspace from one sentence (8-30 s)

- **Before:** Home. The agent warm (one message sent after login). Turbo off.
- **Do:**
  1. Super+` (the key left of 1) opens the overview.
  2. Click the last card, **New workspace**. Press **1** (*Agent builds it*).
  3. Type: `Build me a board that pulls Istanbul weather and the news every 30 minutes` and press Enter.
  4. The Plan Strip grows out of the Island: your sentence on top, a cell per step (its tool icon, the
     verb, done / running / upcoming), the running step's output below.
  5. The agent asks a few short questions with its guesses as defaults and offers chips: click
     **Use these**. **(check)** it may skip the questions when the sentence says it all, and the chip
     words are the model's (it is asked for "Use these" / "Change something").
  6. It proposes the workspace: a dashed cartridge in the top bar and a notice with **Accept**. Click
     **Accept**.
  7. Go to the new workspace (click its cartridge, or Super+<its number>): its tiles land (weather,
     news). **(check)** which tiles the agent picks, and whether they show on accept or on entry.
- **Viewer sees:** one sentence becomes a workspace: plan steps ticking, a question answered with one
  click, the cartridge turning solid, live tiles filling the board.
- **Camera:** real time while typing and clicking; **speed 3-4x** while the strip runs and while the
  proposal is written. Hold 2 s on the finished board.
- **Captions:** at the sentence *Say what you want.*; at the tiles *It builds it.*
- **If it goes wrong:** a slow or failing turn: click the strip's stop key (*Stop the agent*; Esc only
  closes the input), then **Reject** on the proposal if one came; the next take starts from step 1. A
  model error offers **Retry** (Enter). The overview's New workspace card is always there; an unanswered
  workspace proposal also sits on the bar's shelf (Accept / Dismiss).

### 3. Daily use (30-55 s)

- **Before:** Home (Super+1) with the staged tiles; a Terminal (Super+Return) and System (Super+Space,
  `System`, Enter) open on Home so Alt+Tab has two windows. Run `bash ~/showcase-kit/prep.sh check` and
  note its calendar line: it names the take.
- **Do:**
  1. **Dictation:** click the microphone key on the orb's rim (lower left of the dock's orb), say the
     sentence for the take, then press Enter (or click the key again) to stop. The text appears in the
     dock's input; press Enter to send.
     - **Calendar take** (an account is connected): *"Meeting with Ahmet tomorrow at six. Put it in my
       calendar."* The agent calls `calendar_add`; its answer names the calendar. The event lands on
       the **Month** tile (tomorrow gets its dot, the meeting joins the list ahead, a short glow as the
       data changes) and in the clock's dropdown, and it syncs to the account (a phone shows it a moment
       later: optional B-roll).
     - **Reminder take** (no account): *"Meeting with Ahmet tomorrow at six. Remind me, and note it on
       that day."* The agent sets a reminder (it shows on the **Month** tile with the glow) and a day
       note (click the clock: tomorrow has a dot and the note). Do not say "calendar" in this take:
       `calendar_add` would be refused and the strip would show a failed step before the fallback.
     **(check)** the agent makes the calls the take expects; the Month tile refreshes within its 30 s
     poll (speed that wait up in the edit).
  2. **Board in place:** in *Launch board*, type `Book the venue` in the **New card** field and press
     Enter (or the **+** in the field); press a card's arrow key to move it to the next column.
  3. **Groceries in place:** tick *Coffee beans* on the *Groceries* strip (it shows the next two open
     items). (Any tile: select it and press **E**, or double-click its header, for its edit sheet;
     **Done** closes.)
  4. **Move and undo:** drag the *Groceries* tile up onto the **Fun** cartridge in the top bar and let
     go: it leaves Home, a notice says where it went and offers **Undo**. Click an empty spot of the
     desktop and press **Ctrl+Z**: it comes back. **(check)** Ctrl+Z needs the desktop to have the
     keyboard; the notice's Undo is the fallback.
  5. **Alt+Tab:** hold Alt, press Tab twice, let go: the window strip in the Island, then the chosen
     window gets the focus bloom (a soft glow under it that fades).
- **Viewer sees:** speaking adds a meeting; tiles edited where they are; a tile thrown to another
  workspace and called back; the switcher's glow.
- **Camera:** real time; **speed 2x** while the agent answers the dictation.
- **Captions:** *Speak.* / *Edit in place.* / *Undo anything.*
- **If it goes wrong:** no microphone (VM): open the input (click the orb) and type the sentence.
  Dictation needs a downloaded speech model (the key's tooltip says what is missing). A tile dropped in
  the wrong place: Ctrl+Z, or the notice's Undo. No glow on Alt+Tab: Turbo is on (`prep.sh check`).
  A calendar take whose event does not show: the account's calendar may be hidden (Settings > Calendar).

### 4. The agent at work (55-75 s)

- **Before:** Focus workspace (Super+2) opens a Terminal by itself.
- **Do:**
  1. In the terminal: `cd ~/showcase/demo-app && nvim src/cart.js`
  2. Super+Return: a second terminal splits beside it: `cd ~/showcase/demo-app && npm test` (one test
     fails in red).
  3. Click the dock's orb to open the input and type:
     `Run the tests in ~/showcase/demo-app, fix what fails, then run them again.` Enter.
  4. The Plan Strip shows the steps (Run npm test, Edit src/cart.js, Run npm test), each ticking done.
     Neovim shows the fixed line when it reloads the file **(check: if it does not, press `:e` Enter in
     Neovim)**.
  5. Open the input again: `Look at my screen: what is in the Neovim window?` Enter.
  6. The agent asks to see the screen: the permission ask appears over the dock (and as a ticket in the
     Queue's **Needs** lane). Wait a beat (keys in the first 0.8 s are ignored), press **Enter**: allowed
     once. The answer streams in the strip. **(check)** the model calls the screen tool rather than
     guessing.
- **Viewer sees:** the agent working in a real project: commands, an edit, green tests; a permission
  asked and given with one key; the agent reading the screen.
- **Camera:** **speed 3-4x** from the first Run to the last tick; real time on the ask and the Enter.
- **Captions:** *It works where you work.* / *It asks first.*
- **If it goes wrong:** the ask does not appear: Permission requests are not "Ask every time"
  (pre-flight 10), or the model answered without looking. Use the other way to ask about a window:
  Super+A, press 2 (Window), click the Neovim window, Enter: the shot goes into the input; type the
  question. Tests still red after the turn: press the strip's stop key and send the prompt again.
  `prep.sh restore` then `backup` + `stage` resets the project (and everything else).

### 5. Our own apps (75-95 s): quick cuts, 3-4 s each

- **Do** (each from the launcher, Super+Space, typing the name, Enter):
  1. **Cutter** (`Cutter`): Ctrl+O, the **file picker** sheet opens inside the window: Videos >
     Showcase, Ctrl+click the three clips (Ctrl+A picks all), **Add clips**. Press **T**: a text appears
     over the picture; Enter, type `Launch day`, Esc. Press **R** (ripple trim) and drag the end of the
     first clip left: the clips after it move up.
  2. **Models** (`Models`, the local AI manager): the **Installed** tab, then its **Chat** tab; take the
     machine off the network first (the network panel in the top bar: Wi-Fi off, or Settings > Network)
     and ask the local model a short question: it answers offline. **(check)** a model is pulled and
     Ollama runs.
  3. **Disk** (`Disk`): a filesystem's treemap (R or F5 scans; 2 switches to the ring).
  4. **System** (`System`): CPU per core, memory, the process list; press 1 to sort by CPU.
- **Viewer sees:** the OS's own apps in one look: a video editor, a local AI manager, a disk map, a
  system monitor, a shared file picker.
- **Camera:** real time, hard cuts between apps; **speed 2x** while a scan runs.
- **Caption:** *Its own apps. One look.*
- **If it goes wrong:** the picker cannot see the clips: run `prep.sh check` (demo clips). No local
  model: show the **Library** tab instead of the chat (no claim of offline then). A long scan: cut to
  the cached view (the last scan opens at once).

### 6. Themes (95-110 s)

- **Before:** Focus (Super+2) with Neovim on screen, Cutter or System on another side; Paper.
- **Do:** Super+, opens Settings; type `theme`; in the result row pick **Graphite**, wait 2 s,
  **Signal**, wait 2 s, **Paper**. (Or Settings > Appearance, the theme cards.)
- **Viewer sees:** the backdrop, the bar, the dock, every app window and Neovim's colours change
  together, live. **(check)** Neovim follows (its "os" colour scheme is reloaded when the theme's
  colours change).
- **Camera:** real time; Settings small and to one side (Super+V floats it; a window that starts to
  float is fitted into the work area, so it stays clear of the bar and the dock) so the desktop shows.
- **Caption:** *One look, everywhere.*
- **If it goes wrong:** a theme does not apply: pick it again; `os-settings theme paper` from a terminal
  sets it the same way Settings does.

### 7. Close (110-120 s)

- **Do:** Super+1 (Home), close the extra windows (Super+W), pointer to a corner, wait 5 s.
- **Viewer sees:** the calm desktop, the backdrop breathing.
- **Camera:** real time; fade to the name card in the edit.
- **Caption:** *You say it. It builds.* then the name and the dot mark. (The backdrop has a **Mark**
  mode, Settings > Appearance > Backdrop, that draws the dot mark: set it between takes and shoot 3 s of
  it for the end card.)

---

## The 30 s cut

| Time | Shot |
|---|---|
| 0-2 s | Scene 1's first frames, caption *You write, it builds.* |
| 2-20 s | Scene 2: the sentence typed (real time), the strip and the proposal at 4x, Use these, Accept, the tiles landing (real time) |
| 20-28 s | Scene 6: Graphite, Signal, Paper, 2-3 s each |
| 28-30 s | *You say it. It builds.* and the name |

---

## After the shoot

```sh
bash ~/showcase-kit/record.sh status        # make sure nothing still records
bash ~/showcase-kit/prep.sh restore
```

`restore` puts back the files it saved (settings with your theme and dock size, the calendar file,
reminders, day notes, the agent's memories, the tile layout, Home's seeded-tile ledger, the collections
journal, the notification state), moves Home's Welcome note back, removes what stage made (only the
paths in its manifest, each checked to be one of the demo's own), and lists what the shoot made that it
leaves alone: the scene 2 workspace (remove it from its cartridge menu), any tile the agent made, and,
after a calendar take, the event `calendar_add` put in your account (it has synced; restore prints its
uid and the `os-mcp tool calendar_delete` call that removes it). Recordings in `~/Videos` are never
touched. The backup stays in `~/.local/state/os-showcase/`.

Notes: while the shell runs it keeps the notification history in memory and may write it over the
restored copy (the copy stays in the backup). `os-theme` keeps its own backups of theme changes in
`~/attic`. The desktop's time scrubber may still hold snapshots with the demo tiles (they expire).

---

## Steps marked (check)

1. Pre-flight 17: Fun stays quiet once visited that day.
2. Scene 2: whether the agent asks questions first and which chip words it uses; which tiles it picks;
   tiles on accept or on entry.
3. Scene 3: the agent makes the calls of the take (calendar_add, or remind and day_note); the Month tile
   shows the new item within its poll; Ctrl+Z after the tile move reaches the desktop.
4. Scene 4: Neovim reloads the changed file; the model uses the screen tool (and so asks).
5. Scene 5: a pulled local model with Ollama running.
6. Scene 6: Neovim follows the theme live.
7. Recording: the custom shortcut runs `bash .../record.sh toggle`; Cutter's rate stretch range;
   gpu-screen-recorder in a VM (record.sh falls back to wf-recorder by itself).
8. Stage: the tiles made by `os-mcp tool tile_kit` appear on Home at their cells without a shell
   restart; Home redraws without the Welcome note while it is in the backup and with it after restore;
   the board's collection is created by the kit before the cards are added.
