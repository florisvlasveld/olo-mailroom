# Mailroom: how it works inside

`docs/UX.md` has the windows. The shape is that of Tickbox and Datebook: a local copy, a
queue of changes, and a stand-in server for every test. Two things are new: showing other
people's HTML, and sending something that can't be taken back.

## 1. The parts

| Part | What it is |
| --- | --- |
| `engine/` | A crate without windows: the local copy, the queue, the sync, sorting, search, reading and making mail, the stand-ins |
| `gmail/` | A crate with the only code that knows Gmail |
| `imap/` | A crate with the only code that knows IMAP: the connection, and an index that gives each mail a name that stays |
| `jmap/` | A crate with the only code that knows JMAP and Fastmail |
| `page/` | The program `mailroom-page`: the browser engine, in a process of its own |
| `app/` | The program `mailroom`: windows, service and command line |
| `tools/` | Building inside a checkout of an Olo release, testing, packing. Taken from Datebook |

Mailroom is native Rust on `olo_kit`. It uses Olo's `olo_google` for the sign-ins, as it is in
the release it is built with. Its app ID is `io.github.florisvlasveld.Mailroom`. On crates.io
the name `mailroom` is taken, so the crates are called `mailroom-*` and aren't published there.

From others: `mail-parser` and `mail-builder` (reading and making messages), `rusqlite` with
FTS5 (the copy and its search), `ureq` (requests). All are MIT or Apache.

## 2. The layer under it

The engine talks to a provider through one trait. Gmail, IMAP with SMTP, and Fastmail (JMAP) are built.

| A provider must | |
| --- | --- |
| Tell what changed since a cursor | The cursor is bytes the engine can't look into. “Expired” is an answer |
| List and fetch | IDs, headers, everything |
| Apply a change | Add or remove placements, read marks, trash. Doing it twice does no harm |
| Send finished mail, and keep drafts | |

| A provider may | Asked for separately |
| --- | --- |
| Search in its own language | All three. The question is Gmail's, and `imap/` and `jmap/` translate it |
| Aliases and signatures | Gmail and Fastmail: read. IMAP: the person adds addresses (`hub::write_from`) |
| Filters, vacation | Gmail: with the extra permission |

- **A message has a set of placements.** A placement is a label or a folder, with a role
  (inbox, sent, archive, category and so on) and whether a message can be in only one. So a
  folder is the poorer case of a label, and that is how IMAP fits.
- The windows ask what is possible, never which provider it is.
- A made-up provider with folders runs all engine tests too, and so does each real one.
- An account is known by its key (`account::Kind`): the bare address at Google, `imap:ADDRESS` on an IMAP server, and
  `fastmail:ADDRESS`. The same address can be at more than one.
- Olo has the accounts at Google and on IMAP servers. Those at Fastmail are Mailroom's own (`engine/src/ours.rs`): Olo
  keeps an app password for Fastmail, and that opens no JMAP. The person makes an API token there and types it once.
  It is in the login keyring under Mailroom's name (`jmap/src/keys.rs`). An account at Fastmail that only Olo has shows
  on the page with the accounts and nowhere else.

## 3. The local copy

A folder `mailroom/` in the person's data folder. An account has one SQLite file and one
folder for attached files, so an account that goes takes only its own along.

| Table | Holds |
| --- | --- |
| `messages` | Headers, placements, read mark, size, and the words of the first lines |
| `bodies` | The whole message as it came, compressed. Empty for what isn't here |
| `words` | The full-text index: people, subject, text, names of files |
| `labels` | What the provider says of each |
| `threads` | One row per conversation, worked out from its messages, for the list |
| `changes`, `outbox` | The queues |
| `meta` | The cursor, and how far back it is complete |

A second file, `own.db`, holds what is Mailroom's alone and spans accounts: the senders and
what you chose for them, times of snoozes and answers you wait for, templates, signatures and
saved searches. It isn't a copy of anything, so it is backed up once a day beside itself.

What the provider says and what waits to be sent are stored apart. The window shows the first with the
second laid over it, so a sync can't undo an edit that hasn't been sent.

**The list never waits for the whole copy.** It asks for the rows in view. The first account
measured has 244,000 conversations.

## 4. Filling it

Gmail allows 6,000 units a minute per account. Headers cost 20, a whole message 60, and a page
of 500 IDs 5.

1. Labels, and the headers of the newest 100 conversations of the inbox: after two requests and
   those headers there is a list.
2. The inbox whole, newest first, up to 500 messages.
3. The last 30 days whole, what has a star, and drafts.
4. The headers of the rest of the inbox, of Spam and of Trash.
5. Back to the beginning of the chosen period, whole.
6. Attached files over 1 MB stay at Gmail. One search for `larger:1M` tells which messages
   those are, and only of them the parts are fetched one by one.

| Period | A busy account (15,000 a year) |
| --- | --- |
| 30 days | 19 minutes, 78 MB |
| 1 year | 3.9 hours, 0.9 GB |

The filling keeps to 4,000 units a minute, so the person's own work always has room. (The table
counts with that. Google allows 6,000.) It goes on
where it stopped, and stops on a battery under 20% or a metered network.

Each program counts the units it spent, and the window and the service take turns. The one that
takes over can't know what the other spent, so it waits until that minute is over. The file
`filling` beside the copy says who was at it last.

Measured on 2026-12-25 with 30,000 messages in the stand-in, 12,000 conversations in the inbox: the
list comes in 1.3 ms, 40 rows with their words in 0.3 ms, and a search for a common word in 18 ms.

Shortening the period deletes bodies here and nothing at Gmail. Headers stay, so the list and
“have they written before” go on working. Drafts, the outbox, and what is starred, snoozed or
set aside always stay whole.

## 5. The sync

One round for one account:

1. Take the lock. If another process has it, stop.
2. Send the waiting changes.
3. Ask `history.list` what changed since the cursor (2 units).
4. Fetch what is new. Store it and the new cursor in one transaction.
5. Tell the other process which rows changed.

| Moment | Who |
| --- | --- |
| One second after a change | The window |
| Every 15 seconds while the window is in front | The window |
| Every minute, after waking, and when the network returns | The service, and a window behind others |

A minute is shorter than the three of Tickbox and Datebook, because people wait for mail. It is
one request of 2 units. With no network or no accounts, no timer runs. A signal over IMAP
(`IDLE`) can replace the minute later. It asks for a new connection each hour, and an
organisation can have IMAP off, so it isn't the start.

**An expired cursor.** Gmail then answers 404. Mailroom reads all IDs again beside the copy, and
asks Gmail about each message that is missing. Only when Gmail says “not found” does it go. The same happens
when a server with JMAP can't say any more what changed.

### Mail over IMAP

Olo has the list of accounts, their passwords and the names of folders in many languages (`olo-mail`), and its code sends by SMTP.
Mailroom reads those and never writes them. The connection for reading is our own (`imap/`): Olo's drops the answers that
make a quick sync possible.

**An index of our own.** IMAP knows a mail by folder and number, and both change when it moves. The engine wants a name that
stays. So beside the copy there is `imap.db`, with for each mail its folder, number, date, size, marks and the headers that join
conversations.

- A server with `OBJECTID` gives lasting names itself. Elsewhere the name is made from `Message-ID`, date and size. So it is
  the same again when the server numbers a folder anew or the index is lost, and nothing is fetched twice.
- A conversation is named after its first message, as `References` gives it. Two answers find each other also when the first
  mail isn't here.
- It is built from new to old. The inbox shows after its newest 100, and the rest follows.
- Each row knows in which round it changed. The cursor is the number of the round, so a program that dies halfway misses
  nothing.
- A mail that stands in two folders is two mails to the server. A conversation shows it once, and a change goes to each copy
  that it applies to: Done takes the one in the inbox and leaves the one in Sent.

**One round:**

1. Ask for the numbers of all folders (`LIST-STATUS`: one question. Without it, one for each folder, less often).
2. Open only the folders whose numbers changed.
3. With `CONDSTORE` and `QRESYNC`: only what changed. Without: compare the marks of the newest 1,000, and of the rest
   every 15 minutes.
4. A mail that is gone here and new there, with the same name, has moved.

At most three connections for an account. Moving uses `MOVE`, or copy, mark and `UID EXPUNGE`. A server with neither keeps the
old copy, marked as deleted, and Mailroom doesn't show it. Never a plain `EXPUNGE`: that also takes what another program marked.
With read-only on, folders are opened with `EXAMINE`, so the server itself changes nothing.

### Mail over JMAP

It fits almost one to one: lasting names, conversations, labels, “what changed since”, search, identities. `jmap/` is written for
any server and tried with Stalwart. Only for Fastmail is there a way to sign in.

Fastmail has a sign-in for programs by OAuth, and Mailroom's is written (`jmap/src/oauth.rs`). In December 2026 Fastmail
refused every new program: “too many dynamically registered clients”. So the person makes an API token there. It stays the
same until it is removed at Fastmail. When one is refused the keyring is asked again, so the service hears of a new one too.

**Errors.** One account never stops another. 403 and 429 for too many requests wait as long as
Google asks, and otherwise twice as long each time.

## 6. The queue of changes

A change is on the disk before it shows. It says which messages, which placements come and go,
and what it was before.

- It names **messages**, not the conversation. An answer that arrives just before you press
  Done stays in the inbox.
- Adding or removing a label twice does no harm, so a lost answer is simply sent again.
- A whole group is one request (`batchModify`, up to 1,000 messages).
- Undo before it was sent removes it. After that it sends the opposite.
- Refused changes stay with their message until Retry or Discard Change, or until a later change about
  the same reached Gmail.

**Labels themselves aren't in the queue** (`engine/src/labels.rs`). Making, renaming and deleting one asks the provider at once,
on a thread of its own, under the same lock as a round. What waits is sent first, so a change never names a label that
is gone. Then:

- Where a label's ID is its name (IMAP), a new name gives a new ID, also to those in it. The copy, the queue, the settings and
  the windows follow. The copy also keeps which became which, so that Undo finds the label, and leaves out
  one that is gone.
- At Gmail a label has its whole name, `Trips/Norway`. Those in it are renamed first and the label itself last: when it
  stops halfway, the same once more does the rest.
- A folder on a mail server takes its mail along when it is deleted, and at Fastmail a mail has to be somewhere. So the
  mail goes out first: to Archive when it is nowhere else. Fastmail is told to refuse as long as any mail is in it. On
  a mail server the guard lets `DELETE` through only for a folder that the same connection just saw empty. **Between that
  look and `DELETE` is the time of one command**, in which another program could put a mail there. IMAP has no way to
  close that gap.
- The guard lets none of this through but with every change allowed: not read-only, and not in a trial with one label.

## 7. Sending

A second mail to somebody is worse than a late one. Gmail has no way to say “only once”, so
every mail goes through a draft:

1. The finished mail is saved in the outbox, and as a draft in Gmail.
2. The 10 seconds of Undo Send, or the time of Send Later, pass.
3. `drafts.send`. Gmail removes the draft when it sends it.
4. If the answer is lost: is the draft still there? Then it didn't go, and it is sent again. Is
   it gone? Then it went, and Sent has it.
5. If neither can be told, Mailroom asks the person and does nothing.

Sending makes a new message: the sent mail has another ID than its draft had, and Gmail may write
another `Message-ID` in it. So after a lost answer Mailroom looks in the conversation for a sent
mail of that time with the same subject and the same people. It looks four times before it asks.

Every change of a mail's state is one immediate transaction in Mailroom's own file. So two programs
(the window and the service) can't both take it, and Undo either comes in time or doesn't. When
the last program ends, mail that is counting down goes at once, and what goes later waits.

The first real mail, from the owner to the owner, went on 2026-12-26. Step 4 holds there too:
a program that never got the answer found the mail. What else it showed is in `HACKING.md`, under
the stand-in.

**IMAP and Fastmail.** Each provider answers for itself whether a mail went: yes, no, or nobody can tell
(`provider::Went`). There is one more answer, “handed over”: the server took the mail, and the copy in Sent isn't there yet.
Nobody can take back or send such a letter again, and only the filing is tried again. A draft has no lasting ID at either
of them, so it is known by its `Message-ID`.

- **SMTP** remembers nothing. So the index of an IMAP account (`imap.db`, the table `sending`) says how far each sending
  came, and that is on the disk before the mail is handed over. A mail that was begun and has no answer is never sent
  again by itself. What the server refused in so many words is known not to have gone.
- **The copy in Sent.** Olo knows of each server whether it makes one. Where it does, the draft goes. Else the draft
  itself moves to Sent: it has the hidden addresses, which are taken out only of what SMTP gets.
- **Fastmail** sends the draft and files it in one request. A second try carries the state from before the first
  (`ifInState`), so the server itself refuses to do it twice.
- **What an account can do** (whether its key sends, and the largest mail it takes) stands in its copy after each sync
  (`hub::able`). The windows read it there and ask nobody.
- **A whole domain** (`*@example.com`) stands for addresses that nobody lists. `answer::also` makes one of it for one mail,
  and only when a server wrote on it that it was brought there (`Head::brought`). Else an answer could go from a
  colleague's address, or leave the colleague out.

The window of a letter stays until the letter has gone, also when it is the last one. If Gmail
refuses the mail, the letter shows again there, with the reason.

**Who gets it.** Just before it leaves, the addresses in the finished mail are compared with
those the window showed when you pressed Send. If they differ, it doesn't go.

**What it looks like to others.** HTML with the look written into each element, and a plain
text version. The answer has the right thread, `In-Reply-To` and `References`, which Gmail needs
to keep it in the conversation. The original goes along as it was.

**Drafts.** Here at each pause, in Gmail after 5 seconds without a change and on closing. A
draft that was also changed on the phone isn't overwritten: the letter asks which of the two to keep.
Each time Gmail keeps a draft it gives it another ID. Our own file and the copy of the account are two
files, so for a moment they can know it by two names. `post::ours` says which drafts of a conversation
are ours, also then. Nothing else may decide that a draft is another program's.

## 8. Writing

The text field is Olo's own editor (`olo_kit::editor`), which StyledEdit uses for Word and Rich
Text. It has fonts, sizes, lists, quotes, tables, pictures and spelling. StyledEdit keeps its
document in code of its own (MIT), which we take over, and add reading and writing HTML.

So the browser engine only shows mail and never edits it. The original under an answer is kept
as HTML and shown folded. “Turn into text” reads it into the editor, where some of its look is
lost, and the button says so.

A letter is one view (`app/src/write/`) in three places: under a mail, in a window, and in the
windows of signatures and templates without its people. What it holds is on the disk at each
pause, and before an upgrade closes the window. So it comes back with all of its text.

A signature that is written as HTML keeps that HTML as it was typed (`begin::as_source`). What goes
with a mail is made from it by `clean::signature`, the same way as the original under an answer: no
scripts or forms, and a style sheet that holds within the signature alone. The browser engine draws
that result for the preview, so the preview and the mail can't differ.

Under a letter stands a picture of the same result (`app/src/write/sign.rs`). A page process draws it
once, the way it draws a sheet for paper, and ends. The picture is kept for every letter with that
signature. A signature of words alone needs none: the letter draws those itself. It does the same
until the picture is there, and when there is no engine.

## 9. Showing mail

**WPE WebKit**, in a process of its own, `mailroom-page`. It draws into memory of the GPU, and Olo's
window shows that memory as it is (`Window::present_external`). A trial on 2026-12-25 answered the
open questions, first with Fedora's parts and then with our own build of it, and its frames in an Olo
window, straight from the GPU's memory.

### What the trial decided

- **One view, used again and again.** With one mail open the engine takes 224 MB and about 66 MB of
  the GPU's. A view and a process for each of eight messages takes 519 and about 616. The next mail
  in a warm view is there in 11 ms.
- **A view is never higher than the window.** Above 16,384 device pixels WebKit gives no frame and
  the view stays dead. So the engine scrolls inside the view and we draw the scroll bar.
- **A conversation is one page of ours.** Each open message is a frame in it (`iframe`, sandboxed,
  without scripts): a whole document of its own, so old mail without a doctype is drawn by the old
  rules, and one mail can't restyle another. The messages' headers and the folded lines are ours, in
  the same page, so everything scrolls as one.
- **We set the pace.** WebKit draws as fast as we say that a frame was shown: a moving picture ran at
  4,069 frames a second. We say so when the screen has shown it.
- **The height** comes from a script of our own, in a world that the mail can't reach. Scripts in the
  mail are off.
- **Without a GPU** it works through shared memory, with about 400 MB and slower moving pictures.

### What our own build showed

- **Size and memory.** What ships is 143 MB, and 38 packed. With one mail open the page process, the engine's two
  and the trial window took about 190 MB together (each its own share of what they have in common),
  the GPU's memory not counted.
- **Speed**, at 900 by 650 points and double sharpness on an M1 Pro. The first picture of a mail comes
  6 to 9 ms after the question. The last one, with every picture in place, comes after 20 to 100, and
  the slowest of 63 took 148. A conversation of 21 designed mails: 62 and 132. Each step of scrolling
  is there at the next frame of 60 a second.
- **The mail lies over everything that the window draws.** The desktop puts it there. So the scroll
  bar has a strip of 12 points beside it, and nothing of ours can float over a mail unless it is a
  window or a menu of its own. The panel of Undo Send (`app/src/float.rs`) is one: a tip of the kit's that takes
  the pointer. It grabs nothing, so the keyboard stays with the window, and a menu can open and close beside it. The
  desktop doesn't move it when the window gets another size, so it is opened again once that rests.
- **When the engine stops**, the same mail is tried once more, and it comes back at the same place. A
  mail that stops it twice isn't tried again until another one was opened. It shows as plain text.
- **Which GPU.** From v2026.12.25 on Olo says which one the desktop draws with, and the engine takes the
  same. With an older Olo it takes the first. `MAILROOM_GPU` names another. `app/build.rs` looks in Olo's
  source whether it can be asked.

### Two rooms, one inside the other

Mailroom starts the page process with `bwrap`, in a room without a network, without the home folder
and without the desktop's bus. WebKit starts its web process in a second, stricter one within it. If
either can't be made, no designed mail is shown, only plain text. That matters because WebKit by
itself goes on without a sandbox and only writes a line about it.

The engine always lies at `/mailroom` in that room, wherever the app is installed. So WebKit needs no
change of ours, and an update is a new build and nothing else.

### Locks on the network

The trial's hostile mail points outside in 38 places. Without locks 22 requests got out, with all
of them none.

1. The room has no network.
2. A content filter lets through our own two kinds of address and nothing else. A filter that fails to
   load stops the mail from being shown.
3. A content security policy that allows nothing. By itself it leaked.
4. Every navigation is refused. A click becomes a question to Mailroom, and only a web page or an
   address to write to counts as a link.

A mail's own address in the engine has a word in it that no mail can know, and it works once. Without
that, a mail with a frame could show itself in it, again and again.

### Before and around it

- **Before the engine.** Scripts, forms, a mail's own frames, outside style sheets and automatic
  forwarding are taken out of the HTML.
- **Pictures.** Every one is a question to Mailroom, which knows the sender's setting. Those inside
  the mail come from the copy. Those from the internet are fetched by Mailroom without cookies or a
  referrer. Known trackers and pictures of one point are left out also when pictures are on. The choice
  in View ▸ Pictures and the one on a sender's card are looked up for each picture, so a change counts
  at once.
- **Links.** Mailroom opens the browser. The foot of the window shows where a link leads. When its text
  names another address, Mailroom asks first.
- **The way in** is a few sentences: show these messages at this width; it is this high; this link was
  clicked; this is selected. So another engine can take its place, such as Ladybird once Olo ships it
  for ARM.

### On paper

WPE WebKit has no function to print with. So a second page process lays the conversation out as wide
as the paper, with a light look and without the GPU, and nobody sees it (`app/src/print.rs`,
`Engine::for_paper`). When everything has come, `page.js` cuts the page into sheets: it takes the
place of every word and picture, and moves the end of a sheet up until it crosses none of them. The
engine takes a picture of each sheet, 288 pixels to an inch, and `olo_print` makes a PDF of them. The
words go into the PDF below their picture, so that they can be found and copied. The conversation is
taken as it is when Print… is chosen, so the window can go on to another one.

The tests use a printing system of their own (`OLO_CUPS_SOCKET`), never the owner's printers.

### Following its releases

There were seven 2.54 releases in 14 weeks. `tools/engine` builds one from the signed source in a
container. Sound, video, PDF, web fonts, XSLT and remote control are left out, which also leaves out
their faults. A release with a security fix that touches what is left means a new Mailroom.

## 10. Sorting and new senders

The rules are in `UX.md`, section 3. They look at headers, Gmail's categories and `own.db`, and
the outcome is stored with the message, with the rule that decided. The sender's card can
therefore say why. A new choice sorts that sender's mail again.

A sender is known when the copy or `own.db` has mail from or to them. If not, one search at
Gmail for that address (5 units) decides. What an organisation shares with you is its domain,
except for the domains everyone can get an address at, such as gmail.com.

Being new is worked out once, when the first mail comes in after the first sync
(`engine/src/strangers.rs`). At most 40 addresses are asked about in one round, and the rest is let
through. A mail with a code, or with a link to sign in or to set a password, was asked for a moment
ago and never waits. Its words are looked for in four languages, so an unusual one can be missed:
it then waits behind the line like others.

**Priority** of a conversation is in `own.db` only when it differs from what its senders bring about.
So when a sender loses it, only what you said yourself stays.

**A name with another address** (`engine/src/doubt.rs`) is looked for among everyone you wrote to: the
same name, and none of their addresses at the site of this one. Names of one word don't count, and
neither does mail of a list, or mail that Gmail sorts as an update, a promotion or a forum, because
such mail often carries a colleague's name. It is a warning, and it changes nothing about where the
mail goes.

Whether new senders are held is a setting per account in `own.db`. Being new is worked out always
and holding is a view of it, so a change of the setting moves mail in the window and nothing at Gmail.

“Mailroom/Snoozed”, “Mailroom/Set Aside” and “Mailroom/Muted” are labels that Mailroom makes in
Gmail the first time you use them. The times are only here. A label without a time, for example
after a new computer, is shown under Snoozed as “No time”.

Until Gmail has given such a label its number, the queue holds it by a name of our own, so it works
without a network too. The times are in `own.db` (`engine/src/later.rs`). The window and the service
may both bring something back: each step does no harm when it is done twice, and only one of them
gets to tell of it. What is muted leaves the inbox at each answer, and so does what a blocked sender
writes, which goes to Trash. **That is done by this computer**, so it happens when Mailroom runs.

**Leaving a list** takes the first way that the mail offers: one request that the list promises to
understand (RFC 8058, `List-Unsubscribe-Post`), without a cookie or a name, and only when Gmail
checked that the sender is who it says; else its page in the browser; else a mail that is prepared
and that you send.

## 11. Search

- Here: FTS5 over people, subject, text and file names, newest first, while you type.
- At Gmail: the same question in Gmail's words, half a second after the last key, for everything
  before the month from which the copy is complete. A page costs 5 units, and headers 20 each, so
  it shows eight and then Show More.
- The newest come first, so a page can hold only what is here already. Those cost nothing: their
  headers aren't asked for again. The question goes on to the next page until it has four
  conversations that aren't here, ten pages at most.
- The words of Gmail's search box are read by one parser, for both. What only Gmail knows
  (`is:muted`, `in:snoozed`) is asked there alone, and the first part says so.
- Dates are sent as seconds, because Gmail otherwise counts days in Pacific time.

## 12. The sign-in, and two guards

Mailroom reads Olo's list of Google accounts and asks `olo_google::accounts::token` for an access
token. It never writes to that list or to those keyring entries. An account is used when mail was
**allowed** at sign-in, whether or not Mail is ticked.

A program that can't reach the keyring finds no sign-in, and that says nothing about the account. An Agent Screen has a
session bus of its own without the person's keyring, and a keyring can be locked. `account::no_sign_in` tells these
from a sign-in that is gone. `Fault::NoKeyring` and `Fault::Locked` stay with the program that met them: the state of the
account in the copy, the next try of a mail that waits and who is filling the copy stay as they were, because every program
of ours goes by those. Only its own windows say it.

A token lives in memory only. Its type prints as `(token)`. It goes in one header to Google's API
host, and a redirect elsewhere is refused. The page process never has one.

The extra permission for filters is a sign-in of Mailroom's own, in a keyring entry of its own
(`gmail/src/consent.rs`). It asks for `gmail.settings.basic`, and for the address to see whose it is, through Google's page in the
browser and an answer on this computer's own address, and refuses the permission of another account
than the one it asked for. Only requests about filters use it. Forgetting it takes our own entry away and
tells Google nothing: withdrawing it there would end every permission this computer has for the
account, Olo's Mail and Calendar too. Google allows a thousand filters for an account.

**What may be written.** Both guards look at the finished request just before it leaves.

| Mode | What passes |
| --- | --- |
| Read-only | Reading |
| Trial | Reading, changes to messages with one label that the owner names, one new label with a name that is agreed, and mail to the owner's own addresses |
| Everything | Everything Mailroom can do |

A kind of request that the guard doesn't know is refused. The mode is looked up for each request, for
the account that it is for.

## 13. The service

`mailroom --service` starts at login. It does the sync, notifications, snoozes, sending later and
answers that stay away. It sleeps on one alarm for whichever comes first. What was shown or sent
is written down before it is done.

**Olo's Mail.** Read in Olo's code (`v2026.12.23`), not tried yet:

- `olo-mail --service` notifies of new mail. Mail ▸ Quit ends it and leaves a mark, so it doesn't
  start at the next login either, until someone opens Mail.
- One-time codes are read by another program, Olo's phone service. It looks at the accounts that
  are ticked for Mail, and not at that mark.

So quitting Olo's Mail stops the second notification and keeps the codes. Mailroom only explains
this step. It quits nothing itself.

## 14. With the other programs

Olo's rule is that a program doesn't start another to read what it says. Starting one to open a
window is fine.

| What | How | New in that program |
| --- | --- | --- |
| A task | `tickbox --add TEXT`, after Mailroom's own small window | Nothing |
| An event | `datebook --new --title TITLE [--at START] --account ADDRESS [--guest PERSON]…`, or `datebook --new TEXT` when `--help` doesn't have the first | That command |
| Who tells of an invitation | The table `rang` in Datebook's own file, read-only | It writes down that it told |
| A day | `datebook --show DATE` | Nothing |
| Your day beside an invitation | Datebook's own file, read-only, as Datebook reads Tickbox's | Nothing |
| Answering an invitation | The standard answer by mail (`METHOD:REPLY`) | Nothing |
| Your own calendar knows that answer | `datebook --answer`, once the mail went | That command |

The command for the answer was made in Datebook's own repository :

```
datebook --answer yes|maybe|no UID --account ADDRESS [--note TEXT] [--at START]
```

It mails nobody. `ADDRESS` is who was invited, and `START` is the day of a series that the invitation
was about. What has to be said stands in `own.db` (`said`), so it isn't lost when Mailroom ends. A
thread of its own says it (`apps::tell_datebook`), one at a time over all windows, and waits at most
90 seconds, because Datebook may ask Google first. It ends with 0 when it is noted, and with 3 when
the event isn't in the calendar: then we ask once more after 15 minutes. With anything else we stop, and
the log has the number and no address. We first look for `--answer` in `datebook --help`, and leave an older
Datebook alone. With “no”, Datebook also takes away a “Busy” block that it made for the event in
another calendar of the person, as in its own window.

Only one of the two programs tells of an invitation, and that is Datebook when it can. When an invitation comes by mail, the service looks for
`invite UID START` in `rang`: `shown` above 0 means that Datebook told of it, and 0 that it saw it and
kept quiet. Without a row it waits five minutes, because Google may not have put the event in the calendar yet,
and then Mailroom tells of it. It doesn't wait when Datebook isn't here, or when its setting
`background` or `invitations` is off. What waits stands in the account's copy (`held`), so it survives
the end of the service. A mail that was read or left the inbox in that time, or an invitation that
was answered or called off, isn't told of.

An answer is kept in `own.db` (`answers`) by the address that was invited, the event's name and when it
begins. The card first believes the calendar of that address, at that same time. Our own answer counts
until Datebook took it (`heard`), and after that a calendar that asks again is right. A “Busy” block
has the number of the event that it stands for (`datebookBusy`), so it doesn't count as something else.
`~/Projects/olo-calendar/tools/with-mailroom` runs both programs together, with invented accounts.

One more thing would be better with a change in the other program, after its owner agrees:
`tickbox --quick TEXT`, Tickbox's own Quick Add with text in it, instead of our window.

A build for development looks for these programs in `MAILROOM_APPS` alone, never on the `PATH`.

A link to a mail is its address at Gmail, so it works on every device. Mailroom also opens
`mailto:` when you choose it in Preferences ▸ Default Applications, or with Use Mailroom
(`app/src/mailto.rs`), which writes the same choice with Olo's own function. Mailroom looks for it off
the window's thread. When Olo has no entry for Mailroom with `mailto:` in it, nothing is offered.

### New versions of Mailroom itself

The crate [`olo-app-update`](https://github.com/florisvlasveld/olo-app-update), which Datebook has too,
looks for them, fetches one, tries it and puts it in place. Its `SPEC.md` says how, and what a person sees.
`tools/build` takes it at one commit. `app/src/update.rs` has what is Mailroom's own.

- It asks GitHub once a day, on a round of the service or when the window opens or comes to the front. What was found is in
  `~/.local/state/mailroom`, so the service and the window ask once between them.
- Which Olo is here is in its `release.json`. One that was built from source has only the folder there in which it was
  built, and the crate asks `git` which releases are in that source. Where that doesn't tell, a Mailroom for a newer
  Olo is offered too, and Install first asks whether that release is in it: only the person can know.
- An archive has to fit the SHA-256 that is published beside it, hold what it should and no links, and its program has
  to say its version on this computer. Only then does anything change. The program is renamed last.
- The checksum finds a damaged download. It doesn't protect from someone who can publish as us: that person
  can change both. Releases aren't signed.
- `app/src/lacks.rs` asks the system's loader what the engine lacks here. An update asks it of the new
  engine before it takes the place of the old one, and the installer asks `mailroom --lacks`.
- The window goes on as the new program through the kit's own way for an upgrade, with its letters.

## 15. For agents and scripts

| Command | Result |
| --- | --- |
| `mailroom --print [inbox, LABEL, SEARCH]` | Conversations as JSON, without their text |
| `mailroom --show ID` or `SEARCH` | Opens the window there |
| `mailroom --new [ADDRESS] [TEXT]` | Opens a new mail. It never sends. A `mailto:` link does the same, and what it says to attach is left out |
| `mailroom --sync` | One round, and what happened |
| `mailroom --check-update` | What there is, as JSON |
| `mailroom --update` | Installs it, and an open window goes on as it. It can’t ask, so it never installs one `for_a_newer_olo` |

An agent reads the window as Olo's tree of what it shows (`olo-screen tree`), and clicks there. A mail is a
picture to the window, so Mailroom adds what is in it: its text, our own buttons, and each link of the
mail with its words and, as its value, the address where it really leads. They can differ, and the words
are the sender's. The page says where the links are (`links` in `page/src/page.js`), up to 500 of them. One that is
further down is there too, marked as not showing. The text of a letter is the field “Message”.

None of the commands above sends mail. Each menu command also works over the window's socket, as in every Olo
program, and Send is one of them. A program that can reach that socket can press the button too, so
a check there would keep nobody out. Undo Send counts for it as well. `attach:PATH` and
`picture:PATH` put a file in the letter there.

## 16. The stand-in Gmail

A server on this computer that answers like the parts of the Gmail API that Mailroom uses, with
invented accounts: an ordinary one, a very full one, one with only machine mail, an empty one, one
with the API off, one where mail wasn't allowed.

It counts units and refuses over the limit. It can lose an answer after carrying out a request,
forget a cursor, let mail arrive at any moment, and change a draft behind our back. It keeps a list
of every mail that would have gone out, with its addresses. A script asks it how a message is now
(`message`), how many a place has (`count`), and lets another program write in a draft (`draft`).

The pictures in its mail come from a second server that counts who asked. So a test can prove that
nobody did.

As with Datebook, `OLO_GOOGLE_ACCOUNTS`, `OLO_GOOGLE_SECRETS` and `OLO_GOOGLE_API` point the
sign-in elsewhere, and nine more do so for IMAP and for Fastmail, in Olo's lists and in Mailroom's own
(`engine/src/account.rs`). Mailroom refuses to start with some of the twelve, and a debug build refuses to start
without all of them.

## 17. Tests

| What would hurt | The test |
| --- | --- |
| A mail goes twice | The answer is lost after the server sent it, at each step, with a kill in between |
| A mail goes to the wrong person | Every way to answer, then read the list of what went out |
| A mail goes after Undo | Undo at the last moment, with a kill and a sleep in between |
| Text is lost while writing | Kill the program after each pause |
| A sender learns that you read it | A mail with 30 ways to call home. The second server must have heard nothing |
| A mail does something | Scripts, forms, frames and styles that reach outside their place |
| Done hides an answer | An answer arrives between the click and the request |
| A message disappears | The cursor expires and the new list leaves it out |
| Read-only writes | Every command in every menu, and the server got no change |
| A token or a mail leaks | Search logs, process lists and requests for both |
| Snoozed mail doesn't come back | Move the clock, sleep, restart |
| Search misses without saying so | The same question here and at the stand-in |
| It becomes slow | Fill it with 400,000 messages, and measure opening, scrolling and search |

Pictures come from the stand-in, in light and dark, at 1×, 1.25×, 1.5×, 1.75× and 2×.

## 18. The order of building

First the page process in an Olo window. Then reading and triage, then writing, then what comes back
later (snooze, set aside, no answer yet) with new senders, the sender's card, Tickbox and Datebook, and
last Priority, Print and Gmail's filters. Each part was built and tested against the stand-in. A real
account was first only read, after its owner agreed, and then met one label and one mail from the
owner to themselves.

## 19. What could go wrong

- **The engine isn't in Fedora.** We build and ship it, and must follow its security releases. That
  is the largest standing cost of this design.
- **The stand-in shares our misreadings of Gmail.** A first look and a first change in one label
  compare the two.
- **HTML that others make of our mail.** Outlook draws mail with Word. What we send is kept simple,
  and the owner looks at it in other programs before the first release.
- **An Olo release changes its kit or `olo_google`.** Each Mailroom is built and tested against one.
- **Company accounts.** An administrator can limit apps or the API.
- **A lost computer.** The copy is as readable as any file in the home folder, as Olo Mail's is.
  Only an encrypted disk protects it, and the first computer it is made for doesn't have one.
- **The name.** Several server projects are called mailroom. No trademark search was done.
