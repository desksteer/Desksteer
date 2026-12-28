# Desksteer

An open-source real-time computer-use client for open models: you give a task, a vision model reads a window and drives it, one command at a time, as fast as the model can write.

**Status: early development.** What is here today is a Rust client (`client/`: a command-line program and a small floating window), a Python prototype of the same loop, and a small evaluation set. It runs on macOS. Before the code was opened, the client was run end to end on a real desktop with an untrained open model (Qwen4-35B-A3B on one GPU): the command-line program on both task sets (57 of 60 tasks done, the misses are listed in [`prototype/eval/README.md`](prototype/eval/README.md)), and 24 scripted-user scenarios in the window (tasks, approving and dismissing a question, stopping, an instruction during a task, a second task, quitting; 23 passed, and every stop, dismiss and quit took effect). All of this was in a separate test account running in the background. Not run yet: voice input with a microphone, the global shortcut, pausing when the person moves the mouse, and use in the foreground session; [`client/docs/first-run-checklist.md`](client/docs/first-run-checklist.md) lists what is left. An early build (0.0.4, macOS 13 or later, signed and notarized, with Cua Driver inside the app) is on the [download page](https://www.desksteer.com/download/). New in 0.0.4: voice can begin while you are still speaking (off unless you choose it in the small window's menu, see below), "stop" takes effect sooner, and requests that are exactly one command are done without asking the model. Since 0.0.2 a failed task says which side failed (the model endpoint or Cua Driver), what voice hears waits in the text field for a yes, and a window that cannot be read is no longer reported as gone. Of the build before it, the set-up page was run in a test account. Of this build, the automated tests pass, and beginning while you speak was run in Calculator and TextEdit on a real desktop with simulated words, not with a microphone and not through the window; no task has been run yet through the Cua Driver inside the app with the permissions given to Desksteer, and it has not been run on an Intel Mac or on other people's Macs. Expect breaking changes.

## What it does today

- Reads one application window (screenshot plus accessibility elements) through [Cua Driver](https://github.com/trycua/cua) (MIT). The Rust client uses the copy inside its own app when the app was built with one ([`client/scripts/bundle-release.sh`](client/scripts/bundle-release.sh)), else the one you installed; the prototype uses the one you installed.
- Sends that to an OpenAI-compatible chat endpoint that accepts images and streams its reply: your own server, a private deployment, or a hosted API. So far it has been run against a vLLM server only.
- Executes each command line as it streams in: `click`, `double`, `type`, `press`, `scroll`, `wait`, `done`, and `fail` (the model says it cannot complete the task: the task ends as not completed, with the reason it gave).
- Does a request that is exactly one command without asking the model (the window of the Rust client): "scroll down", "press cmd+c", `type "hello"`, and the same in Chinese ([`client/src/instant.rs`](client/src/instant.rs) has the list). The command goes through the same refusals and questions as a command of the model. Anything else goes to the model.
- Can begin while you are still speaking (the window of the Rust client; off unless you choose "Voice: begin while I speak" in its menu). A scroll, or switching to an app that has a window open, is done in the middle of the sentence ([`client/src/early.rs`](client/src/early.rs)); everything else waits until you have said "go". While your words wait, the window in front is already read and sent to your endpoint with them, so that the first step is ready: with this option the screenshot leaves the Mac before you have said yes, and also when you then say "cancel".
- Refuses, in the client, what the model should not do. See [Safety](#safety).

Four things the loop does beyond "screenshot in, click out":

1. The model gets an element list (ids, labels, positions) next to the screenshot.
2. `done` only counts in a turn of its own, after a fresh read of the window, and so does `fail`.
3. Feedback after every turn: which element each click landed on, what changed in the window, what was refused and why.
4. From the second turn on, one line that says what is different in the window compared with the start of the task (elements gone, new, or with another value), so that the model can check the whole result before it writes `done`.

## Try it

The app and the command-line program are in the disk image on the [download page](https://www.desksteer.com/download/), which also says how to set them up. The steps below run the Python prototype from this repository.

You need macOS, Python 3 (standard library only; developed on 3.14), Cua Driver with its two permissions granted, and a model endpoint.

```bash
export DESKSTEER_ENDPOINT=http://127.0.0.1:8000/v1     # your OpenAI-compatible endpoint
export DESKSTEER_MODEL=your-model-name
cd prototype
python3 -m desksteer run --app com.apple.calculator "compute 47 + 58"
```

Optional: `DESKSTEER_API_KEY` (bearer token), `DESKSTEER_EXTRA_BODY` (JSON merged into each request, for example `{"reasoning_effort": "none"}`), `DESKSTEER_DRIVER_CMD` (how to start the Driver; the default is the app in `/Applications`).

**Use a separate macOS account for experiments, not the one you work in.** Note that macOS grants Screen Recording and Accessibility per machine, not per account: an app allowed in a test account is allowed in every account on that Mac.

## Safety

The limits are enforced in the client ([`prototype/desksteer/policy.py`](prototype/desksteer/policy.py)), before a command reaches the desktop:

- Every action carries the task window's process id and window id, so it cannot land in another app.
- Menu bar items and the window's close, minimise and full-screen buttons are never clickable.
- Key combinations come from a short list per app. Anything else is refused.
- System Settings is read-only: navigation only, no typing, no switches.
- After every turn the window list is compared with the start. A window of another app ends the task.
- Hardware serial numbers are removed from the element list before it goes to the model.

Refused commands are logged and reported back to the model. They are never sent.

The window of the Rust client has a switch for testing, off by default ("Relaxed limits"): with it a task may start in any app, nothing is read-only, and the client does not ask before a consequential click. A password field is still typed by the person, and the window shows a mark for as long as the switch is on.

This is a prototype. It has not had a security review. A model that drives a desktop can delete files and change settings inside the app it is given. Do not point it at data you care about.

## Evaluation

[`prototype/eval`](prototype/eval) holds two sets of 30 tasks on four built-in macOS apps, each with a check that reads real state (the display, the document, the files on disk) and a scripted solution that proves the task. See [`prototype/eval/README.md`](prototype/eval/README.md).

Planned: results per model, published together with the raw records, including the tasks a model fails.

## Roadmap

Not promises, and in no fixed order: running and finishing the window and voice input on real desktops, more apps and task families in the evaluation set, Windows and Linux.

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). The name and logo are covered by [TRADEMARKS.md](TRADEMARKS.md). Contributions: [CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md).
