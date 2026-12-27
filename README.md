# Mailroom for Gmail

![Mailroom's window: mailboxes, the list, and a mail](docs/screens/window.png)

Mailroom is a mail program for [Olo Desktop](https://olo-desktop.com), the Linux
desktop in the spirit of BeOS. It shows the mail of all your Gmail accounts together, in
Olo's own windows and menus. A browser engine draws each mail as its sender made it. A
copy of your mail stays on your computer, so you can go on without a network. What you
change then goes to Gmail when the network is back.

Mailroom is not created by, affiliated with, or supported by Google. It isn't part of Olo
either, and Olo's authors don't make it.

| | |
| --- | --- |
| ![A newsletter, in dark](docs/screens/dark-newsletter.png) | ![An answer under a mail](docs/screens/answer.png) |
| A designed mail, here in dark | You answer under the mail |
| ![An invitation](docs/screens/invitation.png) | ![The commands](docs/screens/commands.png) |
| An invitation, with your own day beside it | ⌘K does everything |

## Install

Each Mailroom release is built for one Olo release. Install the one for the Olo you run
(Preferences ▸ About Olo shows its version).

1. Download `mailroom-VERSION-x86_64.tar.zst` from the
   [releases](https://github.com/florisvlasveld/olo-mailroom/releases) for your Olo
   version. The `aarch64` archive is for an Olo built from source at that release's tag,
   since Olo's own releases are x86_64 only.
2. Unpack it and run its installer, which puts everything in `~/.local` (or in the prefix
   you give it):

   ```
   tar --zstd -xf mailroom-*-x86_64.tar.zst
   mailroom/install.sh
   ```

   It says so when the engine needs a package of your system that isn't there, with the
   command that installs it.
3. Start Mailroom from Deskbar's Olo menu, under Other Applications, or run `mailroom` in
   Terminal.

### New versions

Once a day Mailroom looks whether there is a newer one for your Olo, and says so at the foot
of its window. Install puts it in place, and the window goes on where it was, with the mail
you were writing. Nothing is installed without that click. Mail ▸ Check for Updates… looks at
once, and Check for Updates Automatically turns the daily look off. [What’s new](NEWS.md)
lists the changes.

**Install new versions soon.** Mailroom brings its own browser engine, WPE WebKit. Your
system's updates don't reach that one, so a fault in it is mended by a new Mailroom.

When you upgrade Olo, you need the Mailroom built for the new release: one built for an older
Olo may not work with a newer one. Mailroom sees that Olo was upgraded and offers the right
one once it is there, usually within a day. If it doesn't open any more, run
`mailroom --update`, or install it as above. An Olo that you built from source doesn't say
which release it is. Mailroom then offers what is newer for the Olo it was built for itself,
and tells you once of each version for a newer Olo. A Mailroom that you built from source
never looks.

### Your accounts

Mailroom uses the Google accounts you signed in to under Integrations in Olo's
Preferences. You don't sign in again, and it adds no accounts of its own. The first window
lists them and says which are ready.

- **The Gmail API is off.** Google wants it turned on for each account. Turn On… opens
  Google's page for that account. Click Enable there and come back.
- **Mail wasn't allowed.** Sign in to that account again under Integrations, and allow
  Gmail.
- **Mail is announced twice.** Olo's own Mail does it too. Quit it with Mail ▸ Quit, and it
  stays quiet until you open it again. Leave Mail ticked under Integrations: Olo fills in
  one-time codes from your mail through it.

If you want to look around first, tick Read-only on that first page. Mailroom then
changes nothing at Gmail: no read mark, no label, no mail.

A year of mail is kept on your computer at first, which takes about 1 GB for a busy account.
You can choose from one month to everything. Older mail stays at Gmail, and search finds it
there.

## Use

- **Done** (E) takes a conversation out of the inbox, and shows the next. Nothing is deleted.
- The **Focused List** folds newsletters, notifications and other machine mail into one line
  per kind. ⌥⌘1 to ⌥⌘3 change the list: that one, Unread Cards, or everything in order of
  time. ⌥⌘4 opens mail over the list.
- **Priority** (I) puts someone's mail on top of the inbox until it's done.
- **Later**: Snooze (B) brings a mail back at a time you choose. Set Aside (W) keeps it apart
  without one. When nobody answers your own mail, Mailroom can tell you after some days.
- **New senders** wait behind one line until you accept or block them. An answer to your own
  mail and a mail with a one-time code never wait. Mail ▸ New Senders turns this off.
- **Pictures from the internet** wait for a click, because they tell a sender that you
  opened the mail. View ▸ Pictures from the Internet has the other choices.
- **⌘K** finds every command, mailbox, label and person, and shows the key that does it
  faster. The single keys are Gmail's, or Spark's if you like those better. Mail ▸ Single Keys… lists
  them and has the choice.
- **Search** (/) looks on your computer first and then at Gmail. It reads what Gmail reads,
  such as `from:mona has:attachment`.
- **Labels** that you use a lot can stand together under the mailboxes: right-click one and add
  it to Favorites.
- **Copy as Markdown**, ⌥⌘C, takes a mail along to your notes, or only the part you selected.
- **You answer under the mail**: R to the sender, A to everyone. Undo Send holds a mail for 10
  seconds. Send Later takes `friday 9`, in English, Dutch, German or Spanish.
- **Signatures** begin as the ones that Gmail has. Mail ▸ Signatures… makes others, as a text
  or as HTML with a preview. Under your letter they look as they will be sent.
- Mailroom warns you before a mail goes without the file it speaks of, when a link leads
  somewhere else than it says, and when a name you know writes from an address you don't.
- **Who a mail is from and to**: a click on the line under the sender shows every address. A click on a
  name opens that person's card, to write to them, copy the address or choose what happens with their
  mail. **Reply to** shows when an answer would go to another address than the sender's.
- **Unsubscribe** and **Block** stand above a newsletter. Mail ▸ Filters… changes what
  Gmail itself does with new mail. That needs an extra permission, which Google asks you for.
- With [Datebook](https://github.com/florisvlasveld/olo-datebook) on the same computer, an
  invitation shows your own day beside it, and your answer is kept in your calendar. The list says
  what you answered, also when you did that in Datebook. With
  [Tickbox](https://github.com/florisvlasveld/olo-tickbox), ⇧T makes a task of a mail.
- View ▸ Text Size and Spacing change how much fits. A pinch makes a designed mail larger,
  and that is kept for each sender.
- ⌘Z takes back your last steps, also after they reached Gmail.

A small service starts with Mailroom and again at each login. It checks for new mail while no
window is open, tells you about it, and sends what you planned. Mail ▸ Check with No Window
Open turns it off.

Mailroom speaks the languages Olo speaks. Its translations were made by a language model, and
no native speaker has read them yet. Someone who knows a language better is welcome to
correct the file in `app/words`.

## In Terminal and in scripts

```
mailroom --print                    the inbox, as JSON
mailroom --print "from:mona has:attachment"   a search, as Gmail reads it
mailroom --show starred             opens a mail or a place
mailroom --new mona@example.com "Hi Mona,"   begins a mail; you send it yourself
mailroom --sync                     talks with Gmail once
mailroom --check-update             asks GitHub for a newer Mailroom, as JSON
mailroom --update                   the same, and installs it
```

`mailroom --help` has the rest.

## What isn't there yet

- Only Gmail. The layer under the app leaves room for other providers, and none is built.
- Snoozing and sending later are done by your own computer, so it has to be on. Gmail has them
  too, but lets no other program use them. On your phone, a snoozed mail has the label
  “Mailroom/Snoozed”.
- No encrypted or signed mail (OpenPGP, S/MIME).
- No page of settings for your vacation reply and other things of Gmail's own. You find
  those at Gmail.
- Sound and moving pictures in a mail don't play.
- Mailroom is new. Its reading was tried with two real accounts. Writing, labels, snoozing and
  setting aside were tried on a few mails in one of them. Unsubscribing, blocking, filters, and
  the unusual ways a mail can go wrong were only tried with a stand-in server.

## What is kept, and who is told

- The copy of your mail is in `~/.local/share/mailroom`, not encrypted, as with most mail
  programs. Only your own account on this computer can read it. Settings are in
  `~/.config/mailroom`.
- Olo keeps your sign-ins, in the login keyring. Mailroom reads them there, uses them with
  Google and tells nobody else. The extra permission for filters is in the keyring too, apart
  from them. Mail ▸ Filters… can forget it.
- Mail is drawn in a separate process that has no network and can't see your files. No script
  in a mail runs. Mailroom itself fetches the pictures you ask for, without cookies and without
  saying who you are. The server that has them sees your internet address.
- Unsubscribe sends one request to the list, or prepares a mail that you send yourself.
- To look for a new version, Mailroom asks GitHub for its public list of releases. GitHub
  sees that a computer with your internet address has Mailroom, and nothing about you or your
  mail. Mail ▸ Check for Updates Automatically turns that off. When you click Install, the new
  version comes from GitHub too. Mailroom checks that it arrived whole, and that it starts here,
  before it replaces anything.
- Nothing else goes to anyone but Google. Mailroom counts nothing and reports nothing.

## Uninstall

Run the uninstaller from the folder you unpacked:

```
mailroom/uninstall.sh
```

Your mail stays at Gmail. The copy stays in `~/.local/share/mailroom`, because it may hold
drafts and changes that Gmail never got. Delete that folder if you no longer need it.

## Building

`tools/engine` builds the browser engine, in a container, in an hour or two. `tools/build
v2026.12.23` then builds Mailroom against that Olo release. [docs/HACKING.md](docs/HACKING.md)
has how the build works and how to test, [docs/DESIGN.md](docs/DESIGN.md) how the app works
inside, and [docs/UX.md](docs/UX.md) what each window does.

## Licence

MIT, as Olo is. Mailroom is built from Olo's crates, so each archive also carries Olo's
licence, as `LICENSE-OLO`.

The engine is [WPE WebKit](https://wpewebkit.org), as it was released, under the LGPL 2.1
and BSD licences. It is a library of its own in `lib/mailroom/lib`, so you can put another build of
the same version in its place. Its source is with the release of the engine in this repository,
and `tools/engine` is how it was built. ICU, libxml2, libjpeg-turbo and HarfBuzz go with it.
All their licences are in `lib/mailroom/share/licenses`.
