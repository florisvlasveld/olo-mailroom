# Working on Mailroom

`docs/DESIGN.md` says how the parts fit. This page says how to build and test them, and what we
learned on the way. Add to it.

## Building

The engine, once for each release of it. It takes about 10 GB under `/var/tmp` and an hour or two:

```sh
tools/engine configure   # fetches the source, checks it, and makes the container
tools/engine build
tools/engine install     # puts what ships in work/engine
tools/engine page        # builds mailroom-page on it, also after a change in page/
```

The app, inside a checkout of an Olo release:

```sh
OLO_SRC=~/Projects/olo tools/build v2026.12.25 --test --clippy
```

`tools/build` fetches `olo-app-update`, which finds and installs new versions, at the commit that it names
(`UPDATE`). With `OLO_APP_UPDATE_SRC` it takes a clone on this computer.

`tools/engine page` takes a cargo command too: `tools/engine page clippy --workspace -- -D warnings`.

`mailroom-page` is a Cargo project of its own (`page/`). It is built in the container, where the
engine's headers are, and it uses crates that aren't in Olo's lock file. `page/wire/` is what the
two programs say to each other, and both use it.

## About WebKit

Read in the source of 2.54.6, unless it says tried.

- **Scripts off is not off for us.** With `enable-javascript` off, a script of ours in a world of its
  own still runs, also in a sandboxed frame. But WebKit calls no event listeners and no timers
  then, not even ours. Size observers are called. So a click on a link is heard through the
  navigation that WebKit asks about, never through a listener.
- **A link must ask for a window of its own**, or WebKit's security policy stops it before we hear of
  the click (tried). So our script gives each one `target=_blank`, and the frame's sandbox has
  `allow-popups`. The navigation is refused all the same.
- **A click needs what it was pressed on.** If a message is replaced between the press and the letting go, there is
  no click. So `page/src/web.rs` keeps changes back while a button is held, and for 60 ms after it.
- **A policy in the answer's headers doesn't count** for an address of our own kind (tried). So a mail
  can't be told that way to have no frames.
- **A mail must not come in as `srcdoc`.** HTML gives such a document the new rules always. Mail
  without a doctype needs the old ones, so each message has an address:
  `olo-mail://page/PAGE/PART/WORD`, with a word that is new each time and works once.
- **The sandbox gives up quietly.** If bwrap doesn't work, WebKit starts its web process without
  it. `page/src/room.rs` compares the namespaces and refuses.
- **`WEBKIT_EXEC_PATH` works in a developer build only.** The paths of the helpers are compiled in,
  so the engine is built for `/mailroom`, and that folder exists only in the page's room.
- **Its sandbox needs** `/etc`, `/sys/block`, `/sys/bus`, `/sys/class`, `/sys/dev` and `/sys/devices`
  to exist in our room.

- **It draws frames with nothing in them** while a page loads, and says that all of it was painted
  (tried). They are black in a light window. `is_painted` in `page/src/platform.rs` looks at the
  corner, which always has the colour of our ground, and keeps such a frame from Mailroom.
- **A page that is loading can't be changed.** Its frames still ask for the addresses it came with.
  So each load has a number, and what changes before it reports itself waits until it does
  (`arrived` in `page/src/web.rs`).

## About Olo's windows

- **A buffer's number means the same memory** for as long as the program runs. A page process that
  starts again counts from 1 again, so each gets a series of its own (`frame` in `app/src/room.rs`).
- **Don't take a picture away with `set_external_buffer(key, None)`** to show another later. It loses
  its place and only gets it back when it moves. Leave it: Olo hides what isn't placed.
- **The page's picture must stay placed**, also when nothing of it shows (`place` in
  `app/src/pane.rs`). Olo hides what isn't placed and lets go of its buffer.
- **Keys reach an element with the focus**, or one around it. A window needs `track_focus` and a
  `focus` when it opens.
- **What goes takes the focus with it.** Then the kit's frame has the keyboard and our window hears
  nothing. `focus_if_none` in `window_activated` brings it back to ours. Said while the window is
  made it doesn't count: the frame says the same after us, and the last one wins.
- **A view that isn't drawn yet hears no keys**, also when it was given the focus. What is typed
  between a command and the letter it brings is kept by `expects`, `hears` and `heard` in
  `app/src/reader.rs`, and `early` in `app/src/write/mod.rs` puts it in. A new command that brings a
  letter must call `expects`.
- **Ask who has the keyboard with `contains_focused`**, and don't keep a flag of your own for it.
- **A row of buttons is measured** (`foot` in `app/src/reader.rs`): “1 of 27” and a longer name push the
  last one out of the window otherwise.

## Trying it

`tools/try-page` builds the page process and runs the tests that start it, without a screen or a GPU.

The app never meets a real account while it is a debug build: it refuses to start without a stand-in
for each kind of account that Olo has
(`engine/src/account.rs`). `tools/desk` gives it one, on a headless desktop with a home, a bus and a
keyring of its own:

```sh
cd work/olo-v2026.12.25
cargo build -p app_server -p olo-bus -p olo-session -p olo-notifications   # once for each checkout
cargo build -p mailroom --bins --examples
cd ../..
tools/desk start a --light && tools/desk app a
tools/desk do a go:starred && tools/desk shot a /var/tmp/a.png
tools/desk tell a '{"deliver": {"account": "sam@example.com", "from": "eva@example.net", "name": "Eva", "to": "sam@example.com", "subject": "Boat", "text": "Hi"}}'
tools/desk stop a
```

`tools/desk` without words says the rest. `--accounts ordinary+boat` adds an account on an IMAP server
(`+twin`: one with an address that Google has too), and `ordinary@boat` adds it at Fastmail. With `@boat?` only Olo has
that one so far, and `tools/desk tell a '{"fastmail": {"key": "sam@boat.example"}}'` gives a token to type.
`'{"imap": …}'` and `'{"fastmail": …}'` tell those servers something. A desktop has a Tickbox and a Datebook of its own
(`MAILROOM_APPS`), which only write in `asked` what they are asked (a number in `apps/datebook-ends` is
what `--answer` ends with, and `old` there makes a Datebook without it and without `--new --title`), and a day for Datebook's file: 14
January 2027, invented in `engine/src/standin/day.rs`. `tools/desk strangers a` lets two people
write for the first time. What was there at the first sync is never from someone new.
`tools/desk filters a` puts a few filters in an account, with the permission for them. The browser there
only writes down which page it was asked for, so a test answers for Google: `{"consent": "yes"}`, `"no"`,
`"without"` (without the tick for filters) or another account's address.

A desktop's keyring is the folders in `OLO_GOOGLE_SECRETS` and `MAILROOM_SECRETS`. A program that gets names of folders that
aren't there finds no keyring, like one on an Agent Screen.

`MAILROOM_REST=metered` or `battery` lets older mail wait, `MAILROOM_NOW` sets the clock (`2027-01-13T14:05:00+01:00[Europe/Amsterdam]`;
without the zone in brackets the real clock counts), `MAILROOM_MOTION=20` makes
everything move twenty times slower, `MAILROOM_ONLY_LABEL=ID` lets changes through for mail with that
label only (with `MAILROOM_ONLY_LATER=yes` only snoozing, setting aside and Done of it), and
`MAILROOM_READ_ONLY=1` while building makes a program that begins read-only. With
`MAILROOM_READ_ONLY=always` it can't be turned off either.

A debug build says that it is a release with `MAILROOM_VERSION=2026.12.25-5`, and then looks for new ones at
`MAILROOM_UPDATES_FROM`, never at GitHub. `MAILROOM_LACKS=libavif.so.16` makes the computer lack something.
The class `Releases` in `tools/app-test` has such a place, and a Mailroom that was installed from it. The Olo
that it finds is one of its own: built from a clone with the release `olo` in it, or one that tells nothing. A
release build does none of this, so GitHub leaves those tests out.

In an alert, Escape takes the button that says “Cancel” in English, and the first one where none does. Olo translates
the buttons itself. So a Cancel behind another button goes there as `"Cancel"`, never as `w("Cancel")`.

`tools/app-test` runs the whole program on such desktops, several at once. After each test it looks
for a token in the log, the copy and the settings. A test that has to do with time or the keyboard
goes ten times, with others beside it, before it counts: on a quiet computer a letter comes faster
than a test types. A slow computer finds other faults than a busy one. This gives a test the time of one
core, for all of its desktop, and several can go side by side:

```sh
systemd-run --user --scope -q -p CPUQuota=90% tools/app-test a-letter-that-is-held-can-be-written-in-at-once
```

A test that fails once at GitHub and never here is looked at that way before it is run again. The one above
failed there once on 2026-12-26, and had passed in each release before. It had found that a letter that was just sent
could open again as another program's draft, and that ⌘Z then gave that one the keyboard, so that what was typed
did things to the list.

A release build is tested too, as GitHub does it: with `TSESSION_PROFILE=release`, and `OLO_TREE` for a
checkout whose `target/release` has Mailroom, `examples/standin`, `olo-app-server`, `olo-bus`,
`olo-session` and `olo-notifications`. With stand-ins every build finds only the browser,
the Tickbox and the Datebook of the test (`account::standin`), never the real ones. The four programs of
Olo can be links to the installed ones in `~/.local/bin`: that shows whether Mailroom works with an Olo that
is newer than its last release. Don't ask `olo-session` for its `--version`: it begins a session.

`tools/ui-lint` is Olo's layout lint with the states of our windows that are worth a look. Its beginning
says which runs to do before a release. What we do on purpose stands in `meant()`, with the reason. Two notes
stay: at 1.25× and 1.75× a title and the button beside it can round to different device pixels. Each state
has a stand-in of its own, only while it is looked at: all of them at once took 4 GB. Without `work/engine`
no mail is drawn, and every state that waits for one fails with “the mail didn't come”.

`tools/pictures` takes the pictures in `docs/screens/`. Look at each of them after a change in the
drawing: tests and lint don't see a wrong colour or an empty place. `tools/pictures FOLDER writing`
takes only a part of them, somewhere else. The parts are the functions in it. A blinking cursor and a
mail that was just read or not make a few of them differ each time.

Each thread has a copy of its own (`Store`), and each of those has to hear what the person chose
(`Store::choose`) before it writes. One that didn't put mail that had come back in its old place again.
A copy that writes with older choices now takes the mark `sorted` away, and the next one sorts again.

Three things about the kit that cost us time: a popup is a window of its own and doesn't get the
text style of the one it belongs to, so its root sets it. `on_bounds_changed` isn't called for a box
that takes the place of another of the same size, unless it has an id: without one, the buttons that
answer were missing until the window was touched. And the ring of a default button takes 3 points
around it.

## The stand-in Gmail

It is in `gmail/src/standin/`, with its accounts in `engine/src/standin/`. What it is told is at the
top of `told.rs`. Where Google's documentation says nothing, it does what we assume:

- `batchModify` passes over messages that don't exist.
- Putting `TRASH` or `SPAM` on a message takes it out of `INBOX`, and taking them off doesn't put
  it back.
- Units are counted as the table of 2026 says, over a sliding minute, and a request over the limit
  gets 403 with `rateLimitExceeded`.

- An address with an accent before its @ goes into the mail as it is, in UTF-8 (RFC 6532).
- A filter that is there already gets 400, “Filter already exists”. Mailroom doesn't go by those words: it looks
  at the list again. A filter for mail with a label that isn't there gets 400 too.
- Without the extra permission, making or removing a filter gets 403. Reading them doesn't need it.
- Whether Google lets an app that isn't in its list of verified ones ask for this permission, or
  shows a warning first, isn't in the documentation. The first real yes shows it.

These have to be looked at once with a real account, before the app may change anything there.

## IMAP and its two kinds of tests

The scenes of the engine (`engine/tests/scenes/`) run for each provider: `scenes!` and `reading!` make a test
of each. `imap/tests/imap.rs` runs them with the stand-in in `imap/src/standin.rs`, once with everything that
makes a server quick and once with none of it. The program with all stand-ins is `app/examples/standin.rs`.

A stand-in shares our misreadings, so `imap/tests/servers.rs` runs the same scenes with two real servers, Dovecot
and Stalwart, in containers on this computer:

```sh
tools/servers start    # says how to run the tests with them
tools/servers stop
```

What they taught, and the stand-in does now:

- Dovecot answers `STATUS` for the folder that is open with old numbers. So that folder is opened again to
  ask, and never asked for its `STATUS`.
- Stalwart doesn't look in headers at all, and answers “nothing found” instead of “I can't”. Before Mailroom
  believes such an answer it asks once for a header of a mail that is there (`finds_headers`). Without them it
  finds files by the build of a mail, and the rest of a conversation by its subject.
- The lasting names have a newer form, `OBJECTID+`, and a server may have only that one.
- `LIST` names levels that can hold no mail (`\NonExistent`, `\Noselect`).

**Sending.** The stand-in has a mail server for SMTP in it (`imap/src/standin/smtp.rs`). What it takes comes in at whoever has
an account there, and goes nowhere else. `{"imap": {"keeps": true}}` makes it put its own copy in Sent, a fault on `MAIL`,
`RCPT` or `DATA` breaks a sending there, and `nobody@` is refused. `{"imap": {"sent": "sam@boat.example"}}` lists who got
each mail, and `{"fastmail": {"sent": …}}` does the same. `imap/tests/servers.rs` sends through Stalwart's SMTP, with
TLS, from one of its accounts to another.

## JMAP

The same two kinds: `jmap/tests/jmap.rs` with the stand-in in `jmap/src/standin.rs`, and `jmap/tests/servers.rs` with
Stalwart (`cargo test -p mailroom-jmap --test servers`, after `tools/servers start`). No test talks to Fastmail.

What Stalwart taught, and the stand-in does now:

- A server takes only so many requests at once, 4 at Stalwart, and refuses the rest. It says how many in its session. So
  all requests of an account go through one gate (`Gate` in `jmap/src/api.rs`), files too.
- A mail that would be in no mailbox is refused. Done looks up the archive just before the change.
- Stalwart also counts the requests of a minute. `tools/servers` turns that off, as the scenes ask for more than a person.

Seen at two real accounts on 2026-12-25 and 26, reading only, with a year of each:

- `labelIds=TRASH` or `labelIds=SPAM` in a list is enough to be given those. We had assumed that it
  needs `includeSpamTrash=true` too, which Mailroom sends anyway.
- No message in Trash or Spam was also in `INBOX`.
- The number of a part (`partId`) stays the same, and the name of a file (`attachmentId`) is another
  in every answer.
- `has:attachment` in Gmail's search also counts invitations and pictures in the text. Ours counts
  files.
- Gmail's search finds some mail that ours doesn't, for a word that only a file has, we think.

Seen at one real account on 2026-12-26, with one label, one draft and one mail from the owner to
the owner:

- Each time a draft is written it is another message, as we knew, and when we don't name a
  conversation it gets **another conversation** too. A mail that is sent stays in the last one.
- Gmail writes its own `Message-ID` and its own `Date` in a draft, at each change and again at
  sending. So a mail says when it went, whatever we wrote there.
- Everything else came back as it was sent: words, HTML, a picture in the text, and a file with an
  accent in its name. A mail to oneself is one message, in `SENT` and `INBOX`, unread.
- `drafts/send` answers within two seconds. A program that never got that answer finds the mail.
- Putting on the label changed nothing else, and the history had only what we did.

Seen there later that day, with one mail that the owner had given the label: set
aside, snooze and Done do at Gmail what they do at the stand-in, and Undo puts the labels back as they
were. A snoozed mail was back in the inbox within two seconds of its time, with the window open. The
history had ten changes, all of that mail and all ours. Making the two labels needed no more than the
permission that Olo already has. It was a read mail that was alone in its conversation, so putting
back “unread” and a conversation of several mails were only seen at the stand-in.

The stand-in Gmail does the same now (`Mailbox::gmail`). Not seen yet: an answer in a conversation
with others, Trash and Spam put on by us, an alias as sender, a mail over 5 MB, and a refusal.

## Words

Each word a person reads is an English literal in `w("…")`, `say!("…")` or
`count(n, "…", "…")`, or in a list whose items go through `w`. To add one, write its translation in
each of the twelve files in `app/words`. `app/src/words.rs` has the format. The app's tests name every
word that a language lacks, and every translation that lost a `{}`.
`every-menu-is-in-every-language` looks up what the menus show.

The app's own name is never translated. It is Mailroom in every language, with nothing added to it, and a test
looks at that.

Our own files come first, and Olo's own words after them. When Olo has a word with another meaning
(its “Full” is a battery), ours needs a line of its own, and a place in `OUR_MEANING` in the tests. When
one English word means two things of ours, write what it is about behind it: `Set Aside [mailbox]`.
Nobody sees the part in brackets.

`MAILROOM_WORDS=marks` in a debug build puts ⟦⟧ around every word that comes from a catalog. What a
window then shows without them, and isn't a name, an address or a date, can't be translated.

Look at a new window in German, Russian and Japanese before it is done:
`OLO_LANGUAGE=de tools/pictures FOLDER filters`, and `tools/ui-lint --language ru`. German and Russian
have the longest words. A column that holds a word takes its width from it, and a remark in a bar
goes through `remark` in `app/src/view.rs`: it is there whole or not at all.

A time is read in English, Dutch, German and Spanish. The examples beside those fields keep
their English words in the other languages. A test types each example as it stands there.

## Packing

`tools/build v2026.12.25 --release`, then `tools/package BIN ENGINE TREE RELEASE ARCH OUT` makes the
archive of a release. `ci/install-test` installs one in an empty Fedora and lets the engine draw a
mail there. `.github/workflows/build.yml` does the same for each Olo release, on both kinds of
computer, after every test of the windows passed on Olo's own published programs.

While a release is being built, don't push a commit that changes `.github/workflows`. The run then has everything
built and tested, and GitHub refuses to publish it: “Resource not accessible by integration”. (2026-12-27, twice.)

Before a release, let the program of the last one make its files and the new one open them. Unpack the
archive for this computer from the releases page in a folder under `/var/tmp`, and name its program:

```sh
MAILROOM_LAST=/var/tmp/last/mailroom/bin/mailroom tools/app-test the-files-of-the-last-release-open
```

A letter that waits, one for tomorrow, a draft, a snooze and a signature have to survive that. Without `MAILROOM_LAST` the
test says that it isn't run. (Tried on 2026-12-28 with `v2026.12.25-7`.)

The top part of `NEWS.md` stands at the top of each release, where What’s New in Mailroom leads. Write it
before you publish one. Only the part under the first heading goes there: what is new since the last release
has to stand under that one.

Olo's kit changes between releases. A new version of Mailroom goes out for the newest release of Olo only. What came out
for an older one stays there and works on. `app/build.rs` looks in the kit's source for what an older Olo doesn't have:
the source still builds for v2026.12.25.

Don't change a file here while `tools/build` compiles. It copies them with their times, so what was saved before that
build ended counts as built, and the next one leaves it out without a word. `touch` the file and build again. (A change
in `app/build.rs` was missed that way on 2026-12-29. The only sign was the warning “unexpected `cfg` condition name”.)

The engine is made apart, by `.github/workflows/engine.yml`, and kept as the release
`engine-VERSION` of the repository. That has to be there before `build.yml` can work. For a new
WebKit, change `VERSION` and `SHA256` in `tools/engine`, start `engine.yml`, and then `build.yml`.
`newer-engine.yml` looks once a day whether there is one, and opens an issue.
`tools/engine pack` and `unpack` do here what the two do there.

The engine is built on Fedora 44 and has to run elsewhere. Fedora 45 and Arch have a newer ICU and
libxml2, and Arch another libjpeg, so six libraries go with it (`tools/engine libraries`). The
installer names the packages that the rest needs. On x86_64 the engine also needs `libatomic`, for atomic
operations of 16 bytes, which ARM has built in: a build on ARM alone doesn't show that. Tried: an installation on Fedora 44 and 45, and the
engine's own tests on Arch Linux ARM.

## With a very full account

`a_very_full_account` in `gmail/tests/gmail.rs` fills a copy with as many invented messages as you ask
for, and says how long everything takes. With `MAILROOM_FULL_IN` it keeps that copy, to put in a
desktop's `mailroom` folder beside a stand-in with the same `full:N`. On 2026-12-26, on an M1 Pro
that was busy with other tests, 400,000 messages (611 MB, all here whole) gave:

| What | Time |
| --- | --- |
| The window opens with its rows | 0.16 s |
| Another mailbox, of 158,000 conversations | 0.03 s, and 0.5 the first time |
| A search for a word that every mail has | 0.02 s, in the window 0.18 |
| The same while the word is being typed | 0.11 s |
| Done, and a round with nothing new | 1 ms each |

The program then has 113 MB of its own. A search first looks at the newest 2,000 messages, one by one,
and only gathers all that have the words when those don't fill the list (`Store::find`). A word that
is still being typed can't be asked for one by one: each time costs as much as for all mail.

## When mail is read in another way

`Read` in `engine/src/store.rs` keeps what a mail says of itself: whether it has a file, how it begins,
the words it is found by. After a change there or in `engine/src/mail.rs` that makes a difference, give
`READS` the next number. Each copy then reads its mail again, 50 at a time, before it fetches more.
Without it old mail keeps what the older program made of it. At the first look at real accounts
hundreds of mails had the sign of a file and none in them.

## How a mail comes on the screen

1. `app/src/mail.rs` reads the conversation from the copy, on the hub's thread for reading.
2. `app/src/reader.rs` makes the heading and the parts of `mailroom-wire` from it, and holds
   pictures from the internet back by giving them an address that nothing answers.
3. `app/src/pane.rs` gives that to the engine and shows its frames. What is clicked comes back as an
   act: `part:N`, `earlier`, `file:PART:N`, `save:PART` or `label:ID`.
4. A picture that the page wants comes as `Told::Wants`, and the app fetches it: from the mail
   itself, or from the internet without a cookie, a referrer or a name.

## The container

- A container with a network of its own can't reach a proxy on this computer's loopback address.
  `tools/engine page` fetches crates with the computer's network and builds without any.
