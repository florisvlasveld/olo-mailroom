# Mailroom

![Mailroom's window: mailboxes, the list, and a mail](docs/screens/window.png)

Mailroom is a mail program for [Olo Desktop](https://olo-desktop.com), the Linux
desktop in the spirit of BeOS. It shows the mail of all your accounts together, in Olo's own
windows and menus: Gmail, Fastmail, and any provider with IMAP and SMTP. A browser engine
draws each mail as its sender made it. A copy of your mail stays on your computer, so you can
go on without a network. What you change then goes to your provider when the network is back.

Mailroom is not created by, affiliated with, or supported by Google or Fastmail. It isn't part
of Olo either, and Olo's authors don't make it.

| | |
| --- | --- |
| ![A newsletter, in dark](docs/screens/dark-newsletter.png) | ![An answer under a mail](docs/screens/answer.png) |
| A designed mail, here in dark | You answer under the mail |
| ![An invitation](docs/screens/invitation.png) | ![The commands](docs/screens/commands.png) |
| An invitation, with your own day beside it | ⌘K does everything |
| ![The accounts](docs/screens/kinds.png) | ![The card of a sender](docs/screens/sender.png) |
| Accounts at Gmail, at Fastmail and on a mail server | You choose what happens with a sender's mail |

## Install

Each Mailroom release is built for one Olo release. Install the one for the Olo you run
(Preferences ▸ About Olo shows its version). New versions come for the newest
Olo only. On an older Olo the Mailroom you have works on.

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
`mailroom --update`, or install it as above. When you built Olo from source, Mailroom asks
`git` which release is in the folder you built it in. If that doesn't tell, because the folder
is gone for example, Install asks you first whether your Olo includes the release. A Mailroom
that you built from source never looks.

### Your accounts

The first window lists your accounts and says which are ready. Mail ▸ Accounts… brings that page
back.

| Account | Where you add it | What it needs |
| --- | --- | --- |
| Gmail | Olo's Preferences ▸ Integrations | Your sign-in at Google there, with Gmail allowed |
| Fastmail | Mailroom, Add Fastmail Account… | An API token from Fastmail's settings. Its Basic plan has none |
| Any other with IMAP and SMTP | Olo's Preferences ▸ Integrations, as an IMAP account | Your password, or the app password that your provider wants |

What is in Integrations already you don't add again. An account at Fastmail that is there as an IMAP
account has a card in Mailroom too, with Add Token….

- **The Gmail API is off.** Google wants it turned on for each account. Turn On… opens
  Google's page for that account. Click Enable there and come back.
- **Mail wasn't allowed.** Sign in to that Google account again under Integrations, and allow
  Gmail.
- **The token for Fastmail.** Add Fastmail Account… leads you to the right page and says what to tick
  there: “Email”, and “Email submission” to send mail too. With a token that only reads, the account is
  read-only here.
- **Your other addresses.** Gmail and Fastmail tell Mailroom which you have. For a mail server you
  add them yourself: Addresses to Write From…, under the three dots of the account.
- **Mail is announced twice.** Olo's own Mail does it too. Quit it with Mail ▸ Quit, and it
  stays quiet until you open it again. Leave Mail ticked under Integrations: Olo fills in
  one-time codes from your mail through it.

If you want to look around first, tick Read-only on that first page. Mailroom then
changes nothing in your accounts: no read mark, no label, no mail.

A year of mail is kept on your computer at first, which takes about 1 GB for a busy account.
You can choose from one month to everything. Older mail stays with your provider, and search finds it
there.

### What differs between them

You work the same way in every account. A few things depend on the provider:

- **Labels or folders.** At Gmail and Fastmail a mail can have several labels. On a mail server it is in one
  folder, so a label moves it there. When you delete a label, what is nowhere else goes to Archive first.
- **Done** takes a mail out of the inbox. At Fastmail and on a mail server it then stands in Archive, unless it has
  another label.
- **What is set aside or snoozed** has a label “Mailroom/…”, or stands in a folder of that name. You find it
  there on your phone.
- **Gmail alone** has Filters…, Block in Gmail Too and Open in Gmail.
- **Sorting** is best at Gmail, whose own categories help. Elsewhere Mailroom goes by who sent a mail
  and how. What you choose for a sender comes first everywhere.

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
- **Search** (/) looks on your computer first and then at your provider. It reads what Gmail
  reads, such as `from:mona has:attachment`, for every account.
- **Labels**: right-click one, or an account, to make, rename or delete them. No mail is deleted with
  a label. Those that you use a lot can stand together under the mailboxes, with Add to Favorites.
- **Copy as Markdown**, ⌥⌘C, takes a mail along to your notes, or only the part you selected.
- **You answer under the mail**: R to the sender, A to everyone. Undo Send holds a mail for 10
  seconds, and a panel over the mail has Undo until then. Send Later takes `friday 9`, in English, Dutch, German or Spanish.
- **Signatures** begin as the ones that Gmail or Fastmail has. Mail ▸ Signatures… makes others, as a text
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
- ⌘Z takes back your last steps, also after they reached your provider.

A small service starts with Mailroom and again at each login. It checks for new mail while no
window is open, tells you about it, and sends what you planned. Mail ▸ Check with No Window
Open turns it off.

Mailroom speaks the languages Olo speaks. Its translations were made by a language model, and
no native speaker has read them yet. Someone who knows a language better is welcome to
correct the file in `app/words`.

## In Terminal and in scripts

```
mailroom --print                    the inbox, as JSON
mailroom --print "from:mona has:attachment"   a search
mailroom --show starred             opens a mail or a place
mailroom --new mona@example.com "Hi Mona,"   begins a mail; you send it yourself
mailroom --sync                     sends your changes and gets what is new, once
mailroom --check-update             asks GitHub for a newer Mailroom, as JSON
mailroom --update                   the same, and installs it
```

`mailroom --help` has the rest.

## What isn't there yet

- No mail at Microsoft (Outlook.com, Microsoft 365). It takes no password over IMAP any more, and
  Mailroom has no sign-in for it. No POP either.
- Fastmail's own sign-in page. Fastmail takes no new programs there now, so you make a token.
- Snoozing and sending later are done by your own computer, so it has to be on. Gmail has them
  too, but lets no other program use them.
- New mail comes within a minute, and within 15 seconds while the window is in front. No server tells
  Mailroom of it at once yet.
- No encrypted or signed mail (OpenPGP, S/MIME).
- No page of settings for your vacation reply and other things that your provider does. You find
  those there.
- Sound and moving pictures in a mail don't play.
- Mailroom is new. With Gmail, reading was tried in two real accounts, and writing, labels, snoozing and
  setting aside on a few mails in one of them. Unsubscribing, blocking, filters, and the unusual
  ways a mail can go wrong were only tried with a stand-in server.
- Fastmail and mail servers are newer still. At Fastmail, reading was tried in one real account, with one
  label and one mail. Mail over IMAP was tried with a stand-in and with two real servers, Dovecot and
  Stalwart, and not yet at a provider. Tick Read-only first, and tell us what you find.

## What is kept, and who is told

- The copy of your mail is in `~/.local/share/mailroom`, not encrypted, as with most mail
  programs. Only your own account on this computer can read it. Settings are in
  `~/.config/mailroom`.
- Olo keeps your sign-ins and passwords, in the login keyring. Mailroom reads them there, uses them
  with the provider they are for, and tells nobody else. It keeps a token for Fastmail in the same
  keyring, and the extra permission for Gmail's filters. Remove Account… and Mail ▸ Filters… take them
  away again.
- Mail is drawn in a separate process that has no network and can't see your files. No script
  in a mail runs. Mailroom itself fetches the pictures you ask for, without cookies and without
  saying who you are. The server that has them sees your internet address.
- Unsubscribe sends one request to the list, or prepares a mail that you send yourself.
- To look for a new version, Mailroom asks GitHub for its public list of releases. GitHub
  sees that a computer with your internet address has Mailroom, and nothing about you or your
  mail. Mail ▸ Check for Updates Automatically turns that off. When you click Install, the new
  version comes from GitHub too. Mailroom checks that it arrived whole, and that it starts here,
  before it replaces anything.
- Nothing else goes to anyone but the providers of your accounts. Mailroom counts nothing and reports
  nothing.

## Uninstall

Run the uninstaller from the folder you unpacked:

```
mailroom/uninstall.sh
```

Your mail stays with your provider. The copy stays in `~/.local/share/mailroom`, because it may hold
drafts and changes that never got there. Delete that folder if you no longer need it. If you have an
account at Fastmail, choose Remove Account… for it first: that takes the token out of your keyring.

## Building

`tools/engine` builds the browser engine, in a container, in an hour or two. `tools/build
v2026.12.25` then builds Mailroom against that Olo release. [docs/HACKING.md](docs/HACKING.md)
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
