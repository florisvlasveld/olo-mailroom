# What’s new in Mailroom

The newest first. The top part also stands with each release, where What’s New in
Mailroom leads.

## One window without your keyring no longer signs the others out

- A Mailroom that can't reach your keyring, such as one that an agent opens on a screen of its own, made every other
  Mailroom say “sign in again”, while you were signed in. With Fastmail they said that it doesn't accept the API token any
  more. Now only that window says what is wrong: there is no login keyring, or it is locked.
- It no longer holds up your other windows either, when they check for mail, send what waits or fetch older mail.
- After you send a mail, Undo no longer stands so close to the top of its panel.

## Snooze and Send Later read a date with its year

- Snooze and Send Later understand a date with a year, and one with the month first: `12 january 2027`, `jan 12 2027`,
  `Tue, Jan 12, 2027, 12:00`, `January 12th`. They said “This isn’t a moment ahead.” to all of these.
- `mar 12` and `12 mar` are in March. They were read as a Tuesday, which `mar` is in Spanish only. With Olo in Spanish,
  `mar 9` is still Tuesday at 9.

## Files open with two clicks, and Undo goes back to where you wrote

- A PDF has a sign of its own, in a mail and in what you attach. It looked like a text file.
- One click on a file chooses it, and two open it in the program for its kind: a PDF in Viewer. Until now one click opened
  Tracker, with the file in it. Return opens the file that is chosen. In your own mail it is the same.
- Show Source opens the original as a text to read. It only showed the file in Tracker.
- Undo in the panel after Send brings your mail back in the window where you wrote it. It put a mail from a window of its
  own in the main window, among your drafts.
- After you send a mail from Drafts, no other draft opens in its place. The list has nothing chosen until you choose.
- The arrows beside the signature open a menu with all your signatures and No Signature. A click used to take the next one,
  and after No Signature there was nothing left to click. The arrows are there only where the menu Signature at the top isn't.
- More kinds of programs, such as `.lnk` and `.hta`, aren't opened from a mail. You can still save them.

## Undo where you see it, and an Olo that you built from source

- After Send, a panel over the mail says what is going, with Undo and a bar that shows how long you still have. That was a
  grey line at the foot of the window. The keyboard stays where it was, so you can go on with the next mail.
- Send Later says in the same panel when your mail goes, with Undo.
- While you write another letter in that window, the line at the foot is still there instead: the panel would lie over
  your text. It is so in a very small window too.
- The signature stands right under your text, as others will see it. A short answer had a lot of empty room there. A click
  on the signature goes on where your text ends.
- Mailroom now finds out by itself which release is in an Olo that you built from source, and offers the Mailroom for it,
  as it does for an Olo that you installed. Up to now it only said that there was one, and you had to fetch it by hand.
- Where it can't find out, Install asks you first whether your Olo includes that release.
- With Olo in another language than English, Escape in the question about two addresses trusted the new address, and after
  a mailing list that refused to let you go it blocked the sender. It is Cancel now.
- Escape no longer installs a new Mailroom when a note says that your computer lacks something for it.
- In French, the button to install a new version from Check for Updates… now says “Installer”.

## Nothing moves when you don't want it to

- With Reduce motion on in Olo's Preferences ▸ Appearance, rows in Mailroom are in their place at once. Olo has that
  setting from 2026.12.29 on. View ▸ Animations still turns off the movements in Mailroom alone.

## Labels of your own

- You can make, rename and delete labels in Mailroom, at Gmail, at Fastmail and on a mail server, where they are
  folders. Right-click a label or an account in the sidebar for New Label…, Rename… and Delete….
- In the panel of Label… and Move…, type a name that doesn't exist yet. The mail gets the new label, or goes there. A
  slash puts one in another: `Trips/Norway`.
- Deleting a label never deletes mail. What is nowhere else goes to the archive first, and Mailroom tells you
  how many mails that are before you choose.
- Favorites, and the lists you set up for a label, go along with its new name.

## Fastmail, and any mail server

- Mailroom isn't for Gmail alone any more. Accounts at Fastmail and on any server with IMAP and SMTP stand
  beside the ones at Google, with the same lists, keys and commands: reading, search, sorting, Snooze, Set Aside, writing and
  Send Later.
- An IMAP account that is in Olo's Integrations shows by itself. For Fastmail you make an API token once: Mail ▸
  Accounts…, Add Fastmail Account… leads you there. It needs “Email”, and “Email submission” to send mail too.
- A mail goes once. When nobody can tell whether it went, Mailroom asks you.
- Addresses to Write From…, under the three dots of an account on a mail server, takes your other addresses there. With an
  address for a whole domain, such as `*@example.com`, an answer goes from the address that the mail came to.
- This is new. Fastmail was tried in one real account, and IMAP with two real servers but not yet at a provider. Begin
  with Read-only, on the page with your accounts.
- Each account keeps the font and the size that you chose last. New mail and answers from it begin with them, and so
  do templates without a font of their own.
- In a low window your signature shows as one line. It was left out of the window without a word, and it was
  sent all the same.
- A draft that stands by itself has no Done, Star, Set Aside, Snooze or Label… any more. They did nothing there.
- With Gmail's single keys, Y is Done and H is Snooze…, beside E and B, as in Olo's own Mail. H asks until
  when, where Olo's Mail takes tomorrow.

## A button for a whole group

- The page of a group, such as Newsletters, has a Mark All Done button at the right. It was only a tick, in the
  place where a mail has its own Done.
- With Open Mail ▸ Over the List, the senders of a group begin where the subjects of mails do.
- A click in a mail also counts when the mail is marked read at that very moment. It could do nothing.
- In the lines at the foot of the window, Install, Try Again and Use Mailroom are at the right, as in a note.

## Send stands out

- The button that ⌘Return presses is filled: Send, or Send and Done in an answer. With Spark's
  keys that is Send, where the ring stood around Send and Done before.
- Attach, Templates and Send Later have no frame until you point at them.
- The tick of Done is green, on the button and on a mail in the list.
- A signature that you turned from HTML to text, or back, right when the change before it was
  saved, could lose its words. It keeps them.

## Mailroom looks for its own new version

- Once a day Mailroom looks whether there is a newer one for the Olo you run, and says so at
  the foot of its window. Install puts it in place, and the window goes on where it was, with
  the mail you were writing. Nothing is installed without your click.
- Mail ▸ Check for Updates… looks at once, and Check for Updates Automatically, below it,
  turns the daily look off.
- `mailroom --update` does it in Terminal, also when Mailroom doesn't open any more after an
  upgrade of Olo.
- The buttons on a mail in the list look like what they are: an outline is off, a filled sign
  is on, and the one under the pointer has a ground of its own. Set Aside is an arrow to the
  lower left.

## The buttons of a mail say what they do

- The buttons on a mail in the list have a label with their key, and their order is that of
  Spark. Mark as Read takes the place of More, which is a right click.
- Set Aside and Back to the Inbox work there. They did nothing before.

## Links and places

- Agents and scripts find the links of a mail, with the address where each really leads.
- A mail stays where you read it. A star, or a long mail that was read, took you back to its top.

## Keys, email links and font sizes

- Single Keys… has Spark's keys beside Gmail's.
- Mailroom offers to open email links, and Mail ▸ Email Links turns that offer off.
- A shorter menu on a right click, and four more font sizes.
