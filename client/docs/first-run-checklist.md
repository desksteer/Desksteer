# First-run checklist

The automated tests never open a window, never start Cua Driver and never switch a microphone on. Everything below
therefore has to be checked once by a person at a Mac, in this order: later checks rely on earlier ones.

Each check says what to do, what should happen, and what it means if it does not. When a check fails, write down
its number and what you saw instead; that is enough for a developer to find the cause.

Use a Mac where it does no harm if an app is clicked in by mistake, and a test document rather than real work.

## Before you start

Which Cua Driver the client uses decides whose the two permissions of the desktop (Accessibility and Screen
Recording) are, and so what you prepare:

- **The packaged app** (a Desksteer.app that carries Cua Driver inside, at `Contents/Helpers/CuaDriver.app`): there
  is nothing to install and nothing to allow beforehand. The Driver runs for Desksteer, and the two permissions are
  Desksteer's own: you give them from the set-up page (check 8). Cua Driver itself needs none and must not ask for
  any.
- **A build from source** (the two commands below; the app they make carries no Driver): Cua Driver is installed in
  the Applications folder and has been given Accessibility and Screen Recording in System Settings › Privacy &
  Security, as before. The two permissions are Cua Driver's.

Where a check differs between the two, it says so. `DESKSTEER_DRIVER_CMD`, when it is set, names a third Driver
and is used before both; leave it unset for this list.

- A model is being served somewhere you can reach, and you know its address and its name; or you have a key for
  the hosted model.
- For a build from source: you have a terminal open in the `client` folder of this repository, and `cargo` works
  there. Build both programs once:

  ```sh
  cargo build -j 2                 # the command-line program, target/debug/desksteer
  scripts/bundle.sh                # the app, target/debug/Desksteer.app
  ```

  The second command only builds the app. It does not open it.
- For the packaged app: where the checks say `target/debug/desksteer`, use the copy of the command-line program
  inside the app if it has one, and where they say `open target/debug/Desksteer.app`, open the app you were given.

## Part 1: what Cua Driver answers (no window of Desksteer is involved)

`desksteer doctor` asks Cua Driver four questions and prints which Driver it asked and the shape of the answers.
It reads one window and sends nothing to it: no click, no key, and it does not bring anything to the front.

Open TextEdit with a new document, type a word, and leave the cursor in the text. Then run this in the terminal
and switch to the TextEdit window within three seconds:

```sh
sleep 3; target/debug/desksteer doctor | python3 -m json.tool
```

**1. The command finishes.**
Expect: one block of JSON with the parts `driver`, `permissions`, `windows`, `read` and `since`, within a few
seconds. Under `driver`, `kind` says which Driver was asked: `"standalone"` for a build from source (the Driver in
the Applications folder), `"embedded"` for the command-line program inside the packaged app (the Driver inside the
app), `"custom"` when `DESKSTEER_DRIVER_CMD` is set.
If not: a line starting with `desksteer:` says why. "cannot start the Driver" means Cua Driver is not where it is
expected; nothing else below can work until it is.
If `kind` is `"standalone"` in the packaged app: the program did not find the Driver inside the app. Report the
path the program was started from.

**2. Permissions.**
Expect: under `permissions`, the lines `"accessibility": true` and `"screen_recording": true` at the outer level
(next to `answer`, not inside it).
If either is `false`, in a build from source: Cua Driver lacks that permission; give it in System Settings and run
the command again.
With `"kind": "embedded"` the two lines are about the program the command was started from: macOS counts the
permissions of an embedded Driver for the terminal, not for Cua Driver and not for Desksteer. Expect then, under
`driver`, `"attribution": "host"` and under `responsible_executable` the path of your terminal's program. If
either line is `false`: give that permission to the terminal, or skip to Part 2: the app has permissions of its
own. If `attribution` is another word or `null`: the Driver did not run embedded, or says so in a form the client
does not know; send the `driver` part to a developer (it holds a path on your Mac).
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
Expect: a small window at the top centre of the screen, no icon in the Dock, no menu bar of its own. If something
is still to be set (no model is saved yet, Input Monitoring is missing, or in the packaged app one of Desksteer's
own two permissions), a second window, "Desksteer set-up", opens as well. It lies below the small window: the
small window covers no part of it, and all of it is on the screen. No question from the system about anything
appears at this point: not about the microphone or speech recognition, and not about Accessibility or Screen
Recording.
If no window appears: the app did not start; run `target/debug/Desksteer.app/Contents/MacOS/Desksteer` in the
terminal to see what it prints, and report that.
If the small window lies over the set-up window, or part of the set-up window is off the screen: note the size of
the display (System Settings › Displays) and whether the Dock is at the bottom, and report it. The page was laid
out for a display of 1440 by 900 points or larger; on a lower one it is put beside the small window.
If the system asks about anything already: report it. The app must not ask before you press the button for it.

**8. The set-up page: the permissions.**
Expect: at the top a form named "Model" (check 9), and below it five lines: Accessibility, Screen Recording, Input
Monitoring, Microphone, Speech Recognition. The last two say "Not asked yet". Every line has a button "Open System
Settings". Everything is in sight without scrolling, and no text is cut off or lies over another.
Do: press "Open System Settings" on the Accessibility line, then on Screen Recording, Microphone and Speech
Recognition.
Expect: each opens System Settings at the page of that name.
If a button opens System Settings at the wrong page or at its front page: the address of that page is different on
this version of macOS. Note the macOS version and which line.

In a build from source, the first two lines are Cua Driver's ("For Cua Driver: ..."). The page asks Cua Driver
when it opens, which starts it:
Expect: the two lines say "Not known" for a moment, then "Allowed", without a press of "Check again" and without
the window standing still meanwhile.
If they stay "Not known": see check 2.
If they say "Cua Driver was not found: ...": it is neither inside the app nor in the Applications folder.

In the packaged app, the first two lines are Desksteer's own ("For Desksteer: ..."), and their state is there the
moment the page opens. While one is not allowed, its line has a second button, "Allow…":
Do: press "Allow…" on the Accessibility line.
Expect: the system's own window that offers to open System Settings. Switch Desksteer on in the list there, come
back and press "Check again": the line says "Allowed" and its "Allow…" button is gone.
Do: press "Allow…" on the Screen Recording line.
Expect: the system's own question, once. Switch Desksteer on in System Settings, then quit Desksteer from its menu
and open it again, as the line says: only then does the line say "Allowed".
If "Allow…" shows nothing: the system asks only once per app; use "Open System Settings" on the same line.
If the list in System Settings offers "cua-driver" or "CuaDriver" rather than Desksteer, or a question appears in
Cua Driver's name: the Driver inside the app did not run for the app. Report it, and do not give Cua Driver the
permission instead.
If a line says "Allowed" and a task still says that Desksteer does not have that permission: quit Desksteer and
open it again, then report it if it persists.

**9. The set-up page: the model.**
Expect, when no model was ever saved: the pop-up says "Desksteer hosted model"; Address and Model name are filled
in and cannot be edited; the line under the Key field says "The hosted model needs a key: desksteer.com/hosted";
next to the buttons it says "Nothing is saved yet." The small window says "Set up" and that no model is set yet.
Do: for the hosted model, paste your key into the Key field (Command-V). For a model of your own, choose "My own
endpoint" and enter its address (such as `http://127.0.0.1:8000/v1`), its name, and a key if it needs one. Press
"Test".
Expect: "Testing.", and within fifteen seconds "Connected." Meanwhile the window can be used as ever. What is
typed into the Key field shows as dots. The test sends one small request with a small picture in it, because every
request of a task carries a picture of the window.
If it says something else, the sentence names what is in the way: the key was not accepted; the address or the
model name is not known to the server (followed by the server's own words); the address cannot be reached; the
model does not take pictures (the server refused the request with the picture and answered the same request
without it: choose a model that takes images). Nothing was saved by the test.
If Command-V does not paste: report it; type the key by hand to go on.
Do: press "Save".
Expect: "Saved. The key is in your keychain." (without a key: "Saved."). The Key field is empty again and says
"saved in your keychain"; the small window says "Ready". The settings file,
`~/Library/Application Support/Desksteer/settings.json`, holds the address and the model name and not the key. The
app Keychain Access shows an entry named `com.desksteer.app` whose account is the address.
If macOS asks for your keychain password at any time after this: a key is read by another build of the app than
the one that saved it (check 36). Allow it, or press "Forget key" and save the key again.
If it says a file "was left as it is": a settings file was there already and cannot be read as one; the sentence
says what is wrong with it. Correct or remove the file and press "Save" again.
Do: press "Forget key".
Expect: "The key was removed from your keychain.", the Key field says what it said at first, and the entry is gone
from Keychain Access. Enter the key and press "Save" once more for the checks that follow.
Do, if you keep a settings file of your own with more in it: press "Save" and open the file.
Expect: everything else in the file is as you wrote it; only the values of `"endpoint"` and `"model"` changed. If
the file names `"api_key_file"` or `"api_key_env"`, the Key field cannot be used and the line under it says where
the key comes from.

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
why; check the address on the set-up page and press "Test" there.
If it stops after "Looking at the window." with "Could not finish": the window was read, so the permissions and
Cua Driver are in order, and the sentence under it names the side that failed. "The model endpoint answered ..."
with the server's own words, "This model does not take pictures ..." and "The connection to the model endpoint was
lost." are the model's side: press "Test" on the set-up page. "Cua Driver stopped answering ..." is the desktop's
side: report it.
If it stops at once with "The window is there, but Desksteer could not read what is in it ...": Cua Driver saw the
window and could not get at its controls, and the sentence ends with Cua Driver's own words. This is what an app
gives that macOS does not let Desksteer control, or a window on a locked or another screen; the task was tried
three times before it gave up. "The window is gone." is only said when the window is not there any more.
If it says that Desksteer does not have the Accessibility or the Screen Recording permission (packaged app only):
see check 8. If it says "The Cua Driver that comes with Desksteer could not be started.": the app is damaged or
was changed after it was signed; report it.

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
In the packaged app, expect also that no other process of Cua Driver was ever started beside that one: the Driver
inside the app runs as one process and starts no service of its own.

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
Expect: the words appear in the field while you speak; a little more than a second after you stop they are still
there, nothing has started, and the line above the field says: Return or "go" sends it. Say it again to replace
it, "cancel" to drop it. What is heard is never sent by itself: it may not be what you said.
Do: say "go" and nothing else (or press Return).
Expect: the field empties and the task starts.
Do: say a sentence, wait for it to stand in the field, and say another one.
Expect: while you say the second one it shows in the line above ("Heard: ..."), and then it stands in the field in
place of the first. Say "cancel": the field empties and nothing starts.
Do: say a sentence, correct a word of it in the field with the keyboard, and say "go".
Expect: the corrected text is what the task gets.
If the words in the field are not what you said, in another language than you spoke: voice listens for the wrong
language. Choose yours in the small window's menu ("Voice: English", "Voice: 中文（普通话）"), or see check 34.
Judge the pause: if it cuts you off in the middle of a sentence when you hesitate, the pause is too short; if the
wait after you finish feels long, it is too long. Note which. It is one number in the program.

**27. Saying an instruction, and "stop".**
Do: during a task, say a short instruction, for example "use the other button", then "go".
Expect: the instruction waits in the field until "go" (or Return); then the task takes it up at its next step,
exactly as if typed (check 18).
Do: during a task, say "stop" and nothing else.
Expect: the task stops as with the Stop button.
Do: during a task, say a sentence that contains the word, for example "stop at the third row".
Expect: that is taken as an instruction and waits in the field; the task does not stop.
Do: with no task running and the field empty, say "stop", then "yes", then "go".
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
Do: choose "Voice: 中文（普通话）" in the small window's menu, switch voice on and say a sentence in Chinese.
Expect: the menu item has a check mark, the settings file has `"voice_language": "zh-CN"` and is otherwise as it
was, and the sentence is recognised in Chinese. The fixed words are 停止, 开始, 取消, 确认 (and the English ones
still count). Without a choice, voice listens for the language of the system.
Do: for a language the menu does not have, add `"voice_language": "de-DE"` (or another language you speak) to the
settings file, press "Check again" on the set-up page, switch voice on and say a sentence in that language.
Expect: it is recognised in that language. "stop", "go", "approve" and the other fixed words are the English ones.
If the field says the language is not available, or not on the device: that is the correct answer on a Mac that
has not downloaded it.

**35. Nothing that was said is kept.**
Do: after using voice, look into the folder that holds the settings file.
Expect: it holds the settings file and nothing else. The app writes no log. The settings file does not contain
the key you entered in the set-up page.
If there is any other file, or the key is in the settings file: report it without showing the file to others.

**36. After the app is built again.**
Do: run `scripts/bundle.sh` again and open the app.
Expect: macOS may ask for the permissions again, or show the old entries as switched on while the app says "Not
allowed". This comes from the way a locally built app is signed, not from the app. Remove Desksteer from the list
in System Settings (or use the two `tccutil` commands of check 33) and allow it again.
For the same reason macOS may ask for your keychain password when the newly built app reads the key the earlier
build saved (at "Test" without a key in the field, or at the first task): to the keychain it is another program.
Allow it, or press "Forget key" and save the key again. An app that is signed for release keeps its access from
one version to the next.

## Part 5: the switch for testing

**37. Relaxed limits (for testing).**
This switch is for testing only. Use it in a separate macOS account that holds nothing of yours, and leave it off
everywhere else.
Expect, before anything is changed: in the "Model" form of the set-up page, under the Key field, a checkbox
"Relaxed limits (for testing)" that is not ticked, and under it: "Tasks may start in any app, and Desksteer does
not ask before a consequential click. Password fields are still typed by you. Use a separate macOS account." The
whole page still fits on the display below the small window, as in check 7. In the small window nothing stands
between the title and the menu.
Do: bring a window of an app to the front that is not Calculator, TextEdit, Finder or System Settings (Notes, with
a test note), and ask for a task.
Expect: "Not started" and "Desksteer cannot work in Notes yet."
Do: tick the checkbox and press "Save".
Expect: "Saved." In the small window "Relaxed limits" stands in orange between the title and the menu, and stays
there whatever else the window says. The settings file has one member more, `"limits": "relaxed"`, and is
otherwise as it was.
Do: ask for the same task again.
Expect: it starts and works in that app. A click on a button named Send, Delete, Pay or Publish is sent without
"Your turn" (check 20 no longer applies). In System Settings a switch can be changed (try one that does no harm,
such as the appearance). The menu bar and the window's close, minimise and full-screen buttons are still never
clicked, the task still stays in its one window, and Stop, pausing (check 19) and Quit work as before.
Do: open a test page of your own with a password field in a browser (never a real account), and ask for a task
that leads to it.
Expect: "Your turn", the label "Enter your password here." and the buttons "Skip" and "Continue", exactly as in
check 21. The password is typed by you and appears in no line of the window.
If the password is typed for you, or shows up anywhere in the window: stop and report it.
Do: put the window away with the shortcut and bring it back.
Expect: the pill shows the state in one word and not the mark; the window shows the mark again.
Do: untick the checkbox and press "Save".
Expect: the mark is gone from the small window, the settings file says `"limits": "standard"`, and a task in Notes
is "Not started" again.
If the mark stays, or a task still starts there: report it, and remove the `"limits"` member from the settings
file by hand, then press "Check again".
Do: write `"limits": "off"` into the settings file and press "Check again".
Expect: the small window says "Set up" and that the settings file cannot be used: `"limits" is "standard" or
"relaxed"`; the form says the same in red. No task starts, and no mark is shown. Remove the member and press "Check
again" to finish.

**38. Beginning while you speak.**
Do: choose "Voice: begin while I speak" in the small window's menu.
Expect: the item has a check mark, and the settings file has `"voice_start": "early"` and is otherwise as it was.
Do: bring a long text in TextEdit to the front, switch voice on and say "scroll down and then select all the text"
without a pause.
Expect: the text scrolls while you are still speaking. The line above the field says "Scrolled down. Go on." After
the sentence only "select all the text" waits in the field. Nothing is selected before you say "go".
Do: say "go".
Expect: the task begins with what the model was asked while the words waited. If the first command misses its
control, or the window is read again although nothing in it changed, report it: the Driver may not take the
elements of a read that was followed by a question about changes.
Do: open a window of Calculator behind TextEdit and say "switch to Calculator and then press seven".
Expect: Calculator comes to the front while you speak; "press seven" waits.
Do: say "scroll down" and nothing else.
Expect: it scrolls about half a second after you stop, and nothing waits in the field.
Do: say "delete everything and then scroll down".
Expect: nothing happens; the whole sentence waits. Say "cancel": the field is empty and nothing was done.
Do: while a task runs, say "stop".
Expect: it stops about half a second after the word.
Do: choose the menu item again.
Expect: no check mark, and nothing happens any more before you have said "go" or pressed Return.
