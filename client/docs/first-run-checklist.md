# First-run checklist

The automated tests never open a window, never start Cua Driver and never switch a microphone on. Everything below
therefore has to be checked once by a person at a Mac, in this order: later checks rely on earlier ones.

Each check says what to do, what should happen, and what it means if it does not. When a check fails, write down
its number and what you saw instead; that is enough for a developer to find the cause.

Use a Mac where it does no harm if an app is clicked in by mistake, and a test document rather than real work.

## Before you start

- Cua Driver is installed in the Applications folder and has been given Accessibility and Screen Recording in
  System Settings › Privacy & Security.
- A model is being served somewhere you can reach, and you know its address and its name.
- You have a terminal open in the `client` folder of this repository, and `cargo` works there.
- Build both programs once:

  ```sh
  cargo build -j 2                 # the command-line program, target/debug/desksteer
  scripts/bundle.sh                # the app, target/debug/Desksteer.app
  ```

  The second command only builds the app. It does not open it.

## Part 1: what Cua Driver answers (no window of Desksteer is involved)

`desksteer doctor` asks Cua Driver four questions and prints the shape of the answers. It reads one window and
sends nothing to it: no click, no key, and it does not bring anything to the front.

Open TextEdit with a new document, type a word, and leave the cursor in the text. Then run this in the terminal
and switch to the TextEdit window within three seconds:

```sh
sleep 3; target/debug/desksteer doctor | python3 -m json.tool
```

**1. The command finishes.**
Expect: one block of JSON with the parts `permissions`, `windows`, `read` and `since`, within a few seconds.
If not: a line starting with `desksteer:` says why. "cannot start the Driver" means Cua Driver is not where it is
expected; nothing else below can work until it is.

**2. Permissions.**
Expect: under `permissions`, the lines `"accessibility": true` and `"screen_recording": true` at the outer level
(next to `answer`, not inside it).
If either is `false`: Cua Driver lacks that permission; give it in System Settings and run the command again.
If either is `null`: Cua Driver answered in a form the client does not understand. The set-up page will then say
"Not known" for these two lines even when all is well. Send the whole `permissions` part to a developer: it
contains only names and yes/no values.

**3. Which window is in front.**
Expect: under `windows`, `front` names TextEdit in `app`, with `"layer": 0`, `"is_on_screen": true` and a number for
`z_index`. In `stacking`, every entry has a number for `z_index` and `true` or `false` for `is_on_screen`.
If `front` is `null` and every `z_index` is `null`: Cua Driver does not say which window is in front. The app will
then answer every task with "There is no window to work in."
If `front` names a different app, one whose window is behind the others: the numbers run the other way round from
what the client assumes (it takes the largest number as the front). The app would work in the wrong window. Do not
go on to Part 3 before this is fixed.
If `is_on_screen` is missing: windows on other desktops and minimised windows may be picked.

**4. Reading the window.**
Expect: under `read`, `keys` contains at least `snapshot_id` and `elements`; `elements` (the number) is larger than
0; `element_keys` contains at least `element_index`, `role` and `frame`.
If `elements` is 0: Cua Driver cannot read the window (usually Accessibility is missing), or the app in front
shows nothing it can read.
If it says `"failed": true`: Cua Driver answered something that is not a read of the window; `keys` shows the
names of what it answered. Send that part to a developer.

**5. Reading it again when nothing changed.**
Expect: under `since`, `"since_status": "no_change"`; `focused_element` is a short text that starts with a number in
square brackets, such as `[4] AXTextArea`; `focused` is not `null` and its `index` is that same number.
If `since_status` is another word or missing: the client cannot tell "nothing changed" from "something changed", and
the model is told less exactly what its last step did.
If `focused_element` is missing, or `focused` is `null` although `focused_element` has a text: the client cannot
tell the model where the cursor is. Typing into the wrong field becomes more likely. Send the `since` part to a
developer.

**6. Nothing secret is printed.**
Do: open a page or a dialog with a password field, type a made-up password into it, leave the cursor there, and run
the same command again with that window in front.
Expect: the made-up password is nowhere in the output. `focused` says `"password": true`. The serial number and the
hardware UUID of the Mac (shown by About This Mac › More Info › System Report) are nowhere in the output either.
If the password or one of the two numbers appears: stop here and report it. Do not paste the output anywhere.

## Part 2: the app starts and stays out of the way

Open the app:

```sh
open target/debug/Desksteer.app
```

**7. First sight.**
Expect: a small window at the top centre of the screen, no icon in the Dock, no menu bar of its own. If no
settings file exists yet, a second window, "Desksteer set-up", opens as well. No question from the system about the
microphone or about speech recognition appears at this point.
If no window appears: the app did not start; run `target/debug/Desksteer.app/Contents/MacOS/Desksteer` in the
terminal to see what it prints, and report that.
If the system asks about the microphone already: report it. The app must not ask before you press the microphone.

**8. The set-up page.**
Expect: six lines: Settings file, Accessibility, Screen Recording, Input Monitoring, Microphone, Speech
Recognition. The last two say "Not asked yet". Each line but the first has a button "Open System Settings".
Do: press the button on the Accessibility line, then on Screen Recording, Microphone and Speech Recognition.
Expect: each opens System Settings at the page of that name.
If a button opens System Settings at the wrong page or at its front page: the address of that page is different on
this version of macOS. Note the macOS version and which line.

**9. The settings file.**
Do: create the file the first line names, with at least `"endpoint"` and `"model"`, then press "Check again".
Expect: the first line says "Read.", and the small window says "Ready".
If it says the file cannot be used: the sentence after the colon says what is wrong with it.
Expect also, a moment after "Check again": Accessibility and Screen Recording say "Allowed".
If they stay "Not known": see check 2.

**10. Watching the mouse and the keys.**
Do: press the button on the Input Monitoring line.
Expect, the first time: the system's own question whether Desksteer may receive keystrokes. Choose to open System
Settings and switch Desksteer on there. A second press of the button opens that page of System Settings directly,
without a question.
Do: press "Check again".
Expect: the line says "Allowed".
If it still says "Not allowed" after you switched it on: quit Desksteer from its menu and open it again; macOS
often applies this permission only to a newly started app. If it still says so after that, report it. Without this
permission everything works except pausing (check 19).

**11. The window floats and does not take over.**
Do: click in another app, for example TextEdit. Switch to another desktop (Control-Right) and to a full-screen app.
Expect: the small window stays in sight above the other windows on every desktop, and the other app stays the
active one: its name stays in the menu bar and you can go on typing in it.
If the menu bar changes to another name or typing stops reaching the other app: Desksteer made itself the active
app. Tasks would then work in the wrong place. Report it.

**12. Typing into the window and giving the keys back.**
Do: with TextEdit active, click the text field of the small window and type a few letters.
Expect: the letters appear in the small window, not in TextEdit.
Do: press Esc.
Expect: the field is emptied.
Do: click the field again, type a task (see check 16 for one), press Return.
Expect: the task starts, and from then on what you type goes to the other app again.
If keys keep going to the small window after Return: the task's own typing would land in Desksteer. Report it.

**13. Moving the window.**
Do: drag the small window by its background, and by its title, to the left third of the screen and let go; then to
the right third; then to the middle. If you have a second display, drag it there.
Expect: after you let go it snaps to the top left, top right or top centre of the display it is on.
If it can only be dragged by some parts: note which. If it jumps back to the first display: report it.

**14. The shortcut and the pill.**
Do: press Control-Space (or the shortcut you named in the settings file) while another app is active.
Expect: the small window shrinks to a pill that shows one word ("Ready"). The same shortcut brings the window back;
so does a click on the pill.
If nothing happens: macOS may use Control-Space itself to switch the input language (System Settings › Keyboard ›
Keyboard Shortcuts › Input Sources). The last line of the set-up page says whether Desksteer could take the
shortcut. Name another one as `"shortcut"` in the settings file and open the app again.

**15. The menu.**
Do: open the menu at the top right of the small window.
Expect: three speeds with a tick at the current one, "Hide", "Set-up" and "Quit Desksteer". Choosing a speed moves
the tick and changes the word the closed menu shows. "Hide" turns the window into the pill. "Set-up" opens the
set-up page.

## Part 3: a task

Use Calculator for the first task: nothing can be lost in it.

A task starts only when the window in front belongs to one of the four apps the client has rules for: Calculator,
TextEdit, Finder and System Settings (read only). In any other app the window says so and nothing starts. This
limits checks 20 and 21: a test page in a browser cannot be used for them yet.

**16. A task runs.**
Do: bring Calculator to the front, click the small window's field, type `compute 47 + 58` and press Return.
Expect: the window says "Working", shows each step in one line, and ends with "Done" and 105 in Calculator. During
the task Calculator stays the active app.
If it says there is no window to work in: see check 3. If it says the model cannot be reached: the sentence says
why; check the address in the settings file.

**17. Stopping.**
Do: start a longer task, then press the "Stop" button. Start it again, click the small window's field so that it
has the keys, and press Esc twice within a second.
Expect: both ways the window says "Stopped" and "Nothing more was sent." After the first Esc it says "Press Esc
again to stop."
If steps go on after "Stopped": report it at once; this must never happen.

**18. An instruction during a task.**
Do: during a task, type a short instruction into the field and press Return.
Expect: the field empties, and at its next step the task takes the instruction up: the window shows it in one line.
Do: type an instruction at the very end of a task, so that the task finishes before taking it up.
Expect: the instruction is back in the field as a draft. Nothing starts until you press Return.
If a new task starts by itself: report it; this must never happen.

**19. Pausing while you use the computer.**
Do: during a task, move the mouse, then keep still.
Expect: the window says "Paused" while you move and for a moment after, then the task goes on by itself. While
nobody touches the mouse or the keys, the task never pauses.
If it never pauses: Input Monitoring is not in effect (check 10).
If it pauses again and again although you touch nothing: the app takes the task's own clicks and keys for yours.
This means Cua Driver's input arrives without a mark of where it came from. Report it; as a stopgap, switch Input
Monitoring off for Desksteer.
If it pauses when you click inside the small window itself: report it.

**20. A step that is yours: a click that sends something.**
Do: in a test document or a test form with a button named Send, Delete, Pay or Publish, ask for a task that would
press it.
Expect: the window says "Your turn", shows the command and the buttons "Dismiss" and "Approve"; a small label with
an arrow, "The click would land here.", sits right next to the button in question and does not cover it. Nothing is
pressed until you approve. "Dismiss" leaves the button unpressed and the task goes on.
If the label is somewhere else, or on the wrong display with two displays: note where the button was and where
the label appeared. If the label cannot be clicked through (it blocks a click on what is under it): report it.

**21. A step that is yours: a password.**
Do: ask for a task that leads to a password field (a test page of your own; never a real account). None of the
four apps offers a password field that is safe to test with, so this check waits until a test app or a browser is
on the client's list.
Expect: "Your turn", a label "Enter your password here." next to the field, and the buttons "Skip" and "Continue".
Type a made-up password yourself and press "Continue": the task goes on. The password appears in no line of the
window.
If the password shows up anywhere in the window: stop and report it.

**22. Quitting.**
Do: choose "Quit Desksteer" from the menu during a task. Then look in Activity Monitor for a process named
`cua-driver`.
Expect: the windows close, nothing more is sent to the other app, and the `cua-driver` process that Desksteer
started is gone within a few seconds.
If a `cua-driver` process started by Desksteer stays: report it (a process started by something else may
rightly stay).

## Part 4: voice

Voice uses the Mac's own speech recognition, on the Mac. The orange dot that macOS shows in the menu bar while a
microphone is in use is the proof of when the microphone is on and when it is off: watch it throughout this part.

**23. Nothing is asked before you ask for voice.**
Expect: up to now no orange dot ever appeared, and the set-up page still says "Not asked yet" for Microphone and
Speech Recognition.
If the dot appeared earlier: report when.

**24. Switching voice on for the first time.**
Do: with no task running, press the microphone button in the small window.
Expect: the system asks whether Desksteer may use speech recognition, with the sentence "Desksteer turns your
spoken instruction into text when you choose voice." Meanwhile the field says "Waiting for your answer to the
system's question." Allow it. The system then asks about the microphone. Allow it. The field then says
"Listening", the orange dot is on, and the set-up page says "Allowed" on both lines.
If the app disappears when you press the button: it was started in a way that hides its description from the
system. Start it with `open target/debug/Desksteer.app` and report it.
If the field says "Voice is off" with a reason: the reason is the finding. "It needs a newer macOS" is expected
before macOS 14.
If the field says this Mac cannot recognise the language on the device: switch on Dictation in System Settings ›
Keyboard once (this downloads the language), switch it off again if you like, and press the microphone twice.
If nothing happens at all, no question and no change in the field: report it.

**25. Recognition really is on the device.**
Do: switch Wi-Fi off and unplug any network cable. Say a short sentence.
Expect: the words appear in the field as you speak, as before.
If nothing is recognised without a network: recognition is not happening on the Mac. Report it and do not use
voice until it is fixed.

**26. Saying a task.**
Do: with Calculator in front and no task running, say "compute twelve times twelve" and stop speaking.
Expect: the words appear in the field while you speak; a little more than a second after you stop, the field
empties and the task starts.
Judge the pause: if it cuts you off in the middle of a sentence when you hesitate, the pause is too short; if the
wait after you finish feels long, it is too long. Note which. It is one number in the program.

**27. Saying an instruction, and "stop".**
Do: during a task, say a short instruction, for example "use the other button".
Expect: the task takes it up at its next step, exactly as if typed (check 18).
Do: during a task, say "stop" and nothing else.
Expect: the task stops as with the Stop button.
Do: during a task, say a sentence that contains the word, for example "stop at the third row".
Expect: that is taken as an instruction; the task does not stop.
Do: with no task running, say "stop", then "yes".
Expect: nothing starts; the field empties.

**28. Answering a question by voice.**
Do: bring up a question as in check 20. Read it, then say "approve".
Expect: the field said "Say approve or dismiss."; the step is approved.
Do: bring it up again and say "dismiss"; again and say "yes"; again and say "cancel".
Expect: dismissed, approved, dismissed.
Do: bring it up again and say "yes please", or any other sentence.
Expect: nothing is approved; the field says "Not taken as an answer. Say approve or dismiss."
Do: start saying "yes" just before the question appears (you will need a few tries).
Expect: it is not taken as an answer.
If a question is ever approved by words you said before you could have read it: report it; this must never
happen.
If "approve" said clearly after reading is often not taken: note how soon after the question appeared you spoke.
The program waits half a second after a question appears before it accepts an answer.

**29. A password switches the microphone off.**
Do: with voice on, bring up a password question as in check 21.
Expect: the orange dot goes off within a second or two and stays off for as long as the question shows. The field
says "The microphone is off. Type the password yourself." When the question is answered the dot comes back.
If the dot stays on during the question: stop and report it. Do not say or type a real password near the app until
this is fixed.

**30. When the microphone is off.**
Do: press the microphone button again (or click the field and press Command-D).
Expect: the dot goes off; the field says "What should I do?" again.
Do: switch voice on, then hide the window with the shortcut while no task runs.
Expect: the dot goes off. It comes back when the window is shown again.
Do: switch voice on, hide the window during a task.
Expect: the dot stays on during the task (you can still say "stop") and goes off when the task ends.
Do: quit the app with voice on.
Expect: the dot goes off.

**31. Silence is not an error.**
Do: switch voice on and say nothing for two minutes.
Expect: the field keeps saying "Listening" and the dot stays on.
If the field shows "Did not catch that." from time to time, or ends at "Voice stopped after repeated errors.":
the system reports silence in a way the program does not know. Report it with the macOS version.

**32. The microphone changes.**
Do: with voice on, connect or disconnect a headset, or choose another input in System Settings › Sound.
Expect: after a second or two voice works again with the new microphone. The app does not quit.
Do: if you can, try with no microphone at all (a Mac mini without one).
Expect: the field says "Voice is off: no microphone was found."
If the app quits in either case: report it.

**33. Refusing.**
Do: quit the app, run `tccutil reset SpeechRecognition com.desksteer.app` and
`tccutil reset Microphone com.desksteer.app` in the terminal, open the app, press the microphone, and this time
refuse the first question.
Expect: the field says "Voice is off: Speech Recognition is not allowed for Desksteer." No dot. The set-up page
says "Not allowed" on that line and still "Not asked yet" for the microphone.
Do: repeat, allowing the first and refusing the second.
Expect: the same with the microphone's sentence and line.
Do: reset both once more and allow both, so that voice works again.

**34. Another language.**
Do: add `"voice_language": "de-DE"` (or another language you speak) to the settings file, press "Check again" on
the set-up page, switch voice on and say a sentence in that language.
Expect: it is recognised in that language. "stop", "approve" and the other fixed words are still the English ones.
If the field says the language is not available, or not on the device: that is the correct answer on a Mac that
has not downloaded it.

**35. Nothing that was said is kept.**
Do: after using voice, look into the folder that holds the settings file.
Expect: it holds the settings file and nothing else. The app writes no log.
If there is any other file: report its name without opening it to others.

**36. After the app is built again.**
Do: run `scripts/bundle.sh` again and open the app.
Expect: macOS may ask for the permissions again, or show the old entries as switched on while the app says "Not
allowed". This comes from the way a locally built app is signed, not from the app. Remove Desksteer from the list
in System Settings (or use the two `tccutil` commands of check 33) and allow it again.
