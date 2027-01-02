# Mailroom: the windows

The pictures are drawings, not the program. Every name and mail in them is
invented. Sizes are in points.

All of it is built. `docs/screens/` shows the windows as they are.
Until something works, no sign, key or menu command for it shows.

## 1. The choices

1. **Apple Mail's window, Spark's way of working.** Sidebar, list and mail stand beside
   each other. In the list, machine mail folds into one line per kind.
2. **Three lists**, one key apart: Focused List, Unread Cards and Simple List.
3. **One word for finished: Done.** It takes a conversation out of the inbox, marks it
   read and goes to the next. Nothing is deleted.
4. **Rich mail looks as its sender made it**, drawn by a real browser engine. Pictures from
   the internet wait for one click per sender, or as you choose.
5. **You answer under the mail**, in the same place. A new mail has a window of its own.
6. **⌘K does everything**, and shows the key that does it faster. The single keys are Gmail's,
   or Spark's.
7. **Mailroom says what stays on this computer.** Gmail has no way in for snoozing or
   sending later, so those need this computer to be on.
8. **No mail leaves by accident.** Sending waits 10 seconds, and the window names everyone
   who gets it.

## 2. The main window

![The window](pictures/window.png)

It opens at 1240 × 780. The header is 46 high, the sidebar 208 wide and the list 344. The
edges between them can be dragged.

### Sidebar

| Part | What it holds |
| --- | --- |
| Mailboxes | Inbox with a line per account, Starred, Set Aside, Snoozed, No Answer Yet, Drafts, Sent, All Mail. A last line unfolds Spam and Trash |
| Favorites | Labels that you want at hand, in the order you added them. It isn't there while you have none |
| An account | Its labels, nested, and in Gmail's colours at Gmail. On a mail server they are its folders |
| Saved searches | Yours |

- The number is what is unread. The inbox counts mail from people and Priority only: what
  machines send doesn't call for you. At Set Aside, Snoozed, No Answer Yet and Drafts it is how
  many there are.
- What is in Trash or Spam shows there and nowhere else, also when it has a label.
- Dragging mail to a label adds it. With ⌥ it also leaves the inbox.
- Labels that Gmail hides in its own list are hidden here too.
- A right click on a label adds it to Favorites or takes it out, and so does the Go menu for the label you
  look at. It also stays under its account.
- **Labels themselves.** A right click on a label also has New Label…, Rename… and Delete…, with the name of the label. New Label…
  begins in the label that was clicked, and on an account it begins in that account. The Go menu has them for the label
  you look at. They ask the provider and wait for it, so they need a network. The window stays open with the reason when
  it didn't go, and with what you typed.
- **Delete…** looks first, and then says what becomes of the mail: “2 mails are nowhere else. They go to the archive. No mail is
  deleted.” At Gmail a mail simply loses the label. A label with others in it has to be emptied of those first.
- Inbox, Sent and the other mailboxes, and Mailroom's own two, have no Rename… or Delete…. In an account that is read-only
  nothing of this can be chosen.
- A label that you have open stays open under its new name. When it is deleted, here or elsewhere, the inbox comes.
- ⌘S makes the sidebar a narrow strip of signs (section 4). View ▸ Sidebar also has Hidden.

### The list

A row has the sender, the subject and as many words of the mail as fit, with the number of
messages, a paper clip and the time. The dot says unread. The ring around the letter has the
colour of the account, and is left out with one account.

| Do this | Result |
| --- | --- |
| Click | Shows the mail beside it |
| Double-click, or ⌘O | Opens it in a window of its own |
| Point at a row | Done, Priority, Mark as Read, Star, Set Aside and Snooze, over the time. Each says what it does and its single key. The key itself goes to the mail that is chosen. The one under the pointer has a ground of its own, and a star or a bolt is an outline until it is on |
| ⌘-click, ⇧-click, or X | Selects several. The mail makes room for “4 selected” and what you can do. J and K go on and keep what is selected |
| Drag | To a label or a mailbox, or into Tickbox as a task |
| Right click | What is done often with this conversation, and the rest in Sender ▸ and More ▸ (section 13) |

### The mail

A conversation is one stack, with your own answers in it. The last message is open, and so
is every unread one. The others are a line each. Text that was quoted folds into “…”.

**Who it is from and to** stands above it: “to you, Eva and 2 others”. A click on that line shows every name
and address, and the whole date. View ▸ All Addresses does it for all that is open. A click on a name or an
address opens the card of that person (below), and a right click offers New Mail and Copy Address. A
click anywhere else there folds the message. When an answer goes to another address than the sender's,
the line **Reply to** always shows it: that is usual for a newsletter, and a sign of fraud for a bank.

**A mail that somebody passed on** has a card of its own in the message, with who wrote it, when and to
whom. It never folds. Mailroom knows it by its subject, or by the lines that Gmail, Outlook, Apple
Mail and Thunderbird write above it.

A mail is marked as read when you chose it. One that shows by itself, when the window opens or
the one before it went, stays unread until you do something with it. Done is there for mail in
the inbox only.

The header has Done, Star, Set Aside, Snooze, Label, Task, Delete and More. The foot has the
answers by name: Reply to Mona, Reply to Mona and Eva, Forward. When there is one other person,
there is one Reply. At its right end is the place in the list, “3 of 12”, with Previous and Next.

**A bar under the header** holds one fact with its action, and is there only when it applies:

| Fact | Action |
| --- | --- |
| Pictures from the internet are held back | Show, Always for This Sender |
| It is a mailing list | Sender, Unsubscribe… |
| First mail from this address | Accept, Block |
| You blocked this sender | Unblock |
| It is snoozed, or waits for an answer | Back to the Inbox, or Don't Wait |
| It is muted | Unmute |
| You left this list | Block |
| The name is Mona’s, the address isn’t | Show Both, Block |
| You are on Bcc, or the mail names only others | None: Reply to All asks first, because the others would learn that you got it |

**A name with another address.** The bar comes when somebody you wrote to has this name, and an
address at another site. It also comes when the name itself is an address, and not the one that the
mail came from. Show Both says which address you know, with Trust This Address. Until then the
pictures of that mail wait, whatever the setting. The card of a new sender has the sign too, and
Accept All leaves them out. It isn't there for lists, notifications and newsletters.

**Files** stand at the end of the message, each with a sign for its kind, and pictures as pictures. One click chooses a
file. Two open it in the program that Olo has for its kind, which is Viewer for a PDF. Return opens the one that is
chosen, and a right click has the rest. A program isn't opened from a mail: save it if you trust the sender.

**Copy as Markdown**, ⌥⌘C, copies the words that you chose with their headings, lists, tables and links, for
notes and for programs that read Markdown. When you chose nothing, it copies the messages that are open, each
with who, when and the names of its files. Quoted text that stands above it already is left out, and says so.
Select All selects one message: the one you clicked in, or else the one that shows most.

**Print…**, ⌘P, prints the conversation as it shows: an open message in full, a folded one as its
line. On paper every message has its names, addresses and whole date. Quoted text that stands above
it already is left out, and says so. No line and no picture is cut by the end of a page. The panel is
Olo's: a printer or a PDF, the paper, copies and pages. The words of a PDF can be searched and copied.

## 3. The three lists

![Focused List, Unread Cards and Simple List](pictures/lists.png)

The menu beside “Inbox”, View ▸ List, or ⌥⌘1, ⌥⌘2 and ⌥⌘3.

| List | For |
| --- | --- |
| **Focused List**, at the start | Priority on top. Then people by date, and one line for each other kind, on the day of its newest mail |
| **Unread Cards** | Only what is unread, in a card per kind. What you read moves to Seen, except in Priority |
| **Simple List** | Everything by date, with no groups. Priority has its yellow ground |

The headings are Today, Yesterday, This Week, Last Week, Earlier This Month, and then the months. A week
begins on the day that it begins on where you live, as Olo has it.

**Labels** stand at the right in a row, by their own name and in their own colour. When there isn't room for
all, a “+2” says how many more there are. The label whose list you look at isn't repeated. A right click on a
label in the sidebar has Show in the List, and View ▸ Labels in the List has all that occur in the list you
see. A label that you hid in Gmail's own message list isn't there at the start.

Each mailbox and account remembers its own list. The tick beside a day or a group, there while
you point at it, marks all of it done, and ⌘Z brings it all back.

**Groups.** Mail is sorted by rules that you can read, without AI. The first that applies
wins:

| | Goes to |
| --- | --- |
| 1. You chose it for this sender | What you chose |
| 2. You have written to this address | People |
| 3. An invitation, or an answer to one | People, or Invitations if you turn that group on |
| 4. Gmail calls it Promotions | Newsletters |
| 5. Gmail calls it Updates, Social or Forums | Notifications |
| 6. It has an unsubscribe address | Newsletters |
| 7. The rest | People |

Only Gmail has categories. Everywhere else one rule takes the place of 4 and 5: mail that says it was sent by a program, or
comes from an address like `no-reply@`, goes to Notifications. That is coarser than what Gmail knows, and what you choose
for a sender comes first there too.

View ▸ Groups… says for each kind whether it is one line or shown in full, and whether the
groups stay under Today.

**Priority** is yours: a sender or one conversation. For a conversation it is I, the lightning
sign in its row, or ⌘K; for a sender it is the sender's card. What you say about a conversation goes
before what its sender has. Mail in Priority stays there until it is done, also when it was read.
View ▸ Groups ▸ Priority Shows has All, 1, 3, 5 and 10. With more than that the last line says “Show
All 8”. The first start offers the five people you write to most, and View ▸ Groups ▸ People with
Priority… has them and everyone you chose, at any time.

**Pictures from the internet.** Loading one tells the sender that you opened the mail, and
from where. View ▸ Pictures ▸ has the choice, and a sender's card can differ:

| Choice | What happens |
| --- | --- |
| **Ask for Each Sender**, at the start | Held back, with Show and Always for This Sender in the bar |
| Show for Senders I Know | Shown for anyone you wrote to or let through |
| Always Show | Shown, except in Spam and from senders who are held |

Known trackers stay out with each of them.

### A group, and its sender

![A group, and the card of its sender](pictures/sender.png)

A click opens the group in its place. **The sender's card** holds everything about that
sender: which group, pictures, notifications, priority, unsubscribe and block. New Mail, Copy Address
and Show All are there too. It opens with a click on a name or an address above a mail, from the bar,
from a letter in the list, or with ⇧S. Someone who only got the mail as well has the same card, and
your own has nothing to decide.

**Unsubscribe** does it in one step when the list offers that, and says so. Otherwise it
opens the page or prepares the mail, which you send yourself. It then asks whether to mark
the rest of that sender done.

**Block** moves what comes to Trash. With the extra permission Gmail does it itself, also
when this computer is off (section 9).

### New senders

![New senders](pictures/senders.png)

Someone who never wrote to you before waits behind one line at the top. That mail doesn't
notify. Accept puts the sender in the group beside the button, and Block refuses them. Return
reads the mail first, so no key accepts someone by accident. Whoever wrote before Mailroom was
there is never new.

These never wait: an answer to your own mail, someone in your own organisation, a sender you
have mail from (Mailroom asks Gmail about older years), and a mail with a one-time code.

Mail ▸ New Senders ▸ has the choice, for all accounts or for each by itself:

| Choice | What happens |
| --- | --- |
| **Hold**, at the start | Behind the line, without a notification |
| Hold and Notify | Behind the line, and it does notify |
| Don't Hold | In the list like other mail. The bar “First mail from this address” still shows |

Someone you let through or blocked stays so when you change it. With Don't Hold, what was
waiting goes into the list at once.

## 4. Mail over the list

![Mail over the list, with the small sidebar](pictures/over.png)

View ▸ Open Mail ▸ Beside the List or Over the List, or ⌥⌘4. Over the list, a row is one line and the
group names its senders where a mail has its subject: those with something unread first, each with a dot. A mail then
takes the whole width, with ‹ to go back. Any list goes with either. R, A and F, or Reply in the menu of a right
click, open the chosen mail and begin the answer.

A group then opens as a page of its own, with headings for its days. At the top is ‹ to go back to the inbox,
and Mark All Done at the right, for the whole group. It isn't beside ‹, because a mail has its own Done there. In a
narrow window it is only the tick. A mail that you open there goes back to that page, and Previous and Next stay in
the group. When its last mail is done, the inbox shows again. Beside the list a group opens in its place, as before.

The strip has the same places as the sidebar. The Inbox has a blue number for what is unread, and Set Aside
a grey one for how many wait there. Your favorites are squares in their own colours with a first letter, as
many as fit. The sign for labels opens them all as a list.

## 5. Finding and doing

### Commands

![Commands](pictures/commands.png)

⌘K opens over the selected mail. You type what you want, and what it needs behind it:
“snooze friday 9”, “label museum”, “from mona”, “go sent”. Without words it lists what suits
this mail.

Times are typed in English, Dutch, German or Spanish, as in Tickbox and Datebook. The same
field is behind Snooze, Send Later and No Answer. When the mail names a day, that is offered.

**Move** offers the label where that sender's mail went before.

A name after “label” or “move” that doesn't exist yet has a last row, New label “Trips / Norway”. It makes the label and
puts the mail there. The menus of a mail in its own window have New Label… for it, which asks for the name.

Commands answer to the names that other mail programs give them: “archive” finds Done, “bin”
finds Delete, “junk” finds Spam and “folder” finds Move.

### Search

![Search](pictures/search.png)

⌘F or /. Words turn into tokens as you type: a person, a label, a file, a date. A click on a
token changes what it means. Gmail's own words work too, such as `from:mona has:attachment`.

- Results come in two parts: **On this computer**, at once, and **Older, found at Gmail** (or at Fastmail, or your server),
  which comes after it. The first names the month from which it is complete. What is in the
  first isn't said again in the second.
- Offline, the second part says that it can't look.
- Save Search puts it in the sidebar.

## 6. Three ways to say later

| | When | Where it waits | Key |
| --- | --- | --- | --- |
| **Star** | You want to find it again | Stays where it is | S |
| **Set Aside** | Later, without a time | Set Aside, out of the inbox | W |
| **Snooze** | Later, at a time | Snoozed. At the time it comes back on top, with a notification | B |

What came back stands on top, at the time that it came back, and has the sign of Snooze in its row.
A new answer brings a snoozed conversation back at once.

**One panel asks when**, after B, the clock in the header or the clock in a row. Its field reads a moment as
you type it, such as “friday 9” or “jan 12 2027”, and says when the mail comes back. Under it are the
choices, each with its time: This Evening, Tomorrow Morning, Tomorrow Afternoon, This Weekend and Monday
Morning. The first is the day that the mail names, if that is still to come. The mail then comes back in
the morning of that day, or two hours before the time beside it. What you type also finds a choice by its
name.

Times… at the end of the panel has the hours of a morning, an afternoon, an evening and the weekend. They
are 8:00, 13:00, 18:00 and 9:00 at the start. Send Later has the same choices and the same times.

**No Answer Yet.** While writing, the arrow that turns back is Tell Me When Nobody Answers: in 1, 2,
4, 7 or 14 days. It then says “Tell me in 4 days”. If nobody has answered by then, your mail comes
back in the inbox at 08:00 as “No answer for 4 days”.

Gmail has its own snooze, which no other program can use. Mailroom puts the label
“Mailroom/Snoozed” or “Mailroom/Set Aside” on it, so on your phone you find it there. On a mail server those are
folders, and the mail stands in one until it comes back.

## 7. Writing

### Answering

![Answering under the mail](pictures/reply.png)

R answers the sender and A everyone, as in Gmail. ⇧R and ⇧A do it in a window, and so does the
button at the top right of an answer. When you answer the sender alone and others got the mail
too, the line of addresses offers “Add Eva”. If you select words first, they are quoted above your text.

The answer stands under the mail, and the messages above it fold. F forwards it with its files, and
begins in To. A conversation with a draft always shows the draft like this, and Return in the list puts the keyboard
into it. Done, Set Aside and the like are about the mail there, and the draft stays. For a draft by itself they aren't
there: it can be deleted, and no more.

- What you type right after R, A, F or Undo goes into the letter, also when it doesn't show
  yet. Until then no letter is a command of the list.
- The original goes along below your text, behind “…”. A click there shows it, leaves it out,
  or turns it into text that you can cut. Pictures that only say that a mail was opened stay
  behind.
- **Send and Done**, ⌘Return, also finishes the conversation. ⇧⌘Return only sends. In a new
  mail ⌘Return is Send. With Spark's keys the two are the other way round.
- **The filled button** is the one that ⌘Return presses, at the right of the foot, in the colour that Olo's look has for
  what is chosen. A ring around a button, as in dialogs, says that Return presses it. In a letter Return is a new
  line. There is one filled button at a time, and none that deletes. Attach, Templates and Send Later have no
  frame until you point at them. The button is `app/src/filled.rs`, which another app for Olo can take as it is.
- **The tick of Done** is green, on the button, on a mail in the list and beside a heading: it finishes something. The
  button itself isn't filled, because Done stands above every mail. A tick that says how something is, such as Seen,
  has the colour of its words.
- **The arrows beside the signature** open a menu with your signatures and No Signature, and a tick at the one that is
  there. Without a signature “No Signature” stands in its place, with the same arrows, so that you can choose one again.
  Where the row From shows the menu Signature, the arrows aren't there: one place to choose is enough.
- **The row of fonts** can be hidden with the arrow at its end. It then comes back beside text that you
  select, once you let go of the button, and goes when nothing is selected. Format ▸ Always Show Fonts, or
  the arrow in that small bar, brings the row back. In a new mail it is the same.

### New mail

![A new mail](pictures/new.png)

C or ⌘N. **New Mail from Anywhere** in the Mail menu has keys that work in every program: ⌥⌘M, ⌃⌥M,
⌃⌥C or ⌃⇧⌘M. They need Check with No Window Open, and are off at first.

| Part | What it does |
| --- | --- |
| From | Chosen by who you write to: the account and alias you used with them last. It says why |
| To | People you wrote with, the most recent first. Someone outside your organisation has an orange ground. An address that is known gets its name |
| Font | The one chosen last for that account, with its size. For chosen words it is about those words only |
| Text | Fonts, sizes, bold, lists, quotes, links ⇧⌘K, tables, pictures in the text and spelling. Return is one line, without room of its own. “- ” and “1. ” start a list, Return in an empty item ends it, and ⇧⌘V pastes without a look |
| Templates | Your own, with blanks such as [name]. Mailroom doesn't send while a blank is empty |
| Signature | The one that Gmail or Fastmail has, at first. Signatures… makes others, and says which address has which. While you write, it stands under the text as it will be sent, with its pictures and its layout, and one line below the last word, however short the text is. A click on it goes on where the text ends. On a dark desktop its colours are turned, as those of a mail are |
| Files | Drop them anywhere. One click chooses a file, two open it, and the cross takes it away. Gmail takes 35 MB in all, another provider what it says itself, and the window tells you before you send |
| Saved | Every pause on this computer, and shortly after that in Drafts at your provider |

**A signature in HTML.** Edit as HTML, in the window Signatures, shows the HTML of the chosen one with
a preview beside it, or below it in a narrow window. The preview is what others get: on white, with
its pictures. The line under it says when something won't arrive: a picture without an address on
the web, a style sheet, or HTML that can be read in two ways. Scripts and forms never go along. Edit
as Text goes back. It asks first when a layout or pictures would be lost. New from Gmail's
Signature, in the menu Mail there, begins with a copy of the one that Gmail has.

**Before it goes** Mailroom asks only when something looks wrong: “attached” in the text and
no file, no subject, an empty blank, or an address that is new and looks like one you know.

**Undo Send.** A panel over the foot of the mail says what is going, with Undo and Send Now, and a bar runs out
in 10 seconds. View ▸ Undo Send has 5, 10, 20 and 30. Undo, or ⌘Z, puts you back in the text where you were: in a
window of its own if you wrote the mail in one, and else in Mailroom's window.

- It stands above the buttons that answer, and over a list alone at its end. It takes clicks and never the
  keyboard: the next key is for the list. A menu or a click elsewhere leaves it where it is.
- Send Now is quieter than Undo, because it can't be taken back.
- After you send a mail from Drafts, the list has nothing chosen. The next draft is another letter, and it would look as
  if that is the one you sent. ↓ or a click chooses one, and Drafts opens with its first one the next time.
- When the time is over it says for a moment that the mail goes. When that takes longer, the foot says it.
- With Animations off, or Olo's Reduce motion on, the bar goes down once a second.
- While you write another letter in that window, and in a window too low or too narrow, a line at the foot says the
  same and counts the seconds: the panel would lie over what you type. A letter in a window of its own counts in that
  window.

**Send Later** keeps it as a draft at your provider and sends it from this computer. The window says
“Goes tomorrow at 08:00, if this computer is on.” Without Check with No Window Open it says “if
Mailroom is open”. Another Time… reads words such as “friday 9”. The same panel confirms it with
Undo, and the list says “Goes Fri”. The mail itself then has Edit and Send Now.

After up to two hours of delay it still goes. After more than that it comes back as a letter that
says so, and you send it or choose another moment. The same happens when your provider refuses a mail,
and when nobody can tell whether it went.

**While you write** nothing takes the letter or the keyboard away: not a mail that arrives, and not
the conversation leaving the list. If another program changed the draft, the letter says so, with
Take Theirs and Keep Mine.

In the dark the text is light. The colours you choose are shown so that they can be read there,
and go out as they are.

## 8. With Tickbox and Datebook

Only for programs that are on this computer.

**Invitations.**

![An invitation](pictures/invitation.png)

The card shows your day from Datebook with the new event in it, and what it crosses. Yes, Maybe and
No send the usual answer by mail to who invited you, with a note if you like, from the address that
was invited. Undo Send counts for it too. An answer is for one address and one time: another day of
the same series asks again, and so does an event that was moved. In the list an answered invitation has
“You said yes” (or maybe, or no) in the place of its first words, wherever you answered. Once the mail went, Datebook notes
the answer in your own calendar, and nobody gets a second mail about it. If Datebook doesn't want
to, because its changes are off, the card says that it didn't write it down. When Google hasn't put
the event there yet, Datebook is asked once more after a quarter of an hour. An older Datebook
doesn't know this, and can go on showing the event as not answered (`DESIGN.md`, section 14).

**A task.** ⇧T asks for the words of the task, with the subject filled in, and gives them to Tickbox
with a link to the mail. A date, #project, @label and p1 work as they do there. The link also works
on a phone, where it opens Gmail. Mail at another provider has no page to link to, so there it is the words alone.

**An event.** ⇧E opens Datebook's New Event with the subject, the day the mail names, and the account
the mail came to. Datebook offers to invite the people the mail is between, and invites nobody by
itself. With an older Datebook, the subject and the day go there as one line of text, and you add the
people yourself.

## 9. Accounts and settings

![The first start](pictures/start.png)

Mailroom uses the Google and IMAP accounts in Olo's Integrations. You don't sign in again. An account at Fastmail you add
in Mailroom, with Add Fastmail Account… on the page with the accounts.

| Account | What it says |
| --- | --- |
| Ready | How many messages are here, and how many follow |
| Mail wasn't allowed at sign-in | “Olo may not read this account’s mail.” with Open Integrations |
| The Gmail API is off | “The Gmail API is off for this account.” with Turn On… |
| At Fastmail, and only Olo has it | “With an API token of Fastmail, its mail comes here too.” with Add Token… |
| Fastmail refuses the token | “Fastmail doesn’t accept the API token any more.” with New Token… |
| None | “There are no mail accounts yet”, with Add Fastmail Account… and Open Integrations |

**Fastmail.** You make an API token once in Fastmail's settings, and paste it in Mailroom. The window opens those settings
for you, says what to choose there, and asks Fastmail whose token it is before it keeps it. A token that can only read
makes the account read-only here. One without “Email submission” reads and sorts, and can't send. The window says so when
you add it. An answer asks for another token before you write a word, with New Token… to add it at once. Remove Account… takes the copy of the mail and the token off this computer. It asks
first, and says so when a change still has to go. The token itself works until you remove it at Fastmail.

**Addresses to write from.** Gmail and Fastmail tell Mailroom which you have. At Fastmail that can be a whole domain,
`*@example.com`. An answer then goes from the address that the mail was brought to, when Fastmail wrote that on it. An
address in To alone isn't enough: it can be a colleague's. A mail server has no list. There, Addresses to Write From… under
the three dots of the account takes your own, one on each line, also `*@example.com`. The server decides which of them it
sends for you, and Mailroom shows its words when it refuses.

**How far back.** Complete mail is kept for 1 month, 3 months, 1 year, 3 years or everything,
per account. It starts at 1 year. The page says what each takes: a year of a busy account is
about 1 GB. Attached files over 1 MB are fetched when you open them, unless you tick Keep
Files Too. Older mail stays with your provider, and search finds it.

While the battery is under 20%, or on a metered network, only the inbox and new mail are
fetched. The page then says what the rest waits for.

A shorter period only removes copies from this computer, never mail from your account.

**Extra permission.** Gmail's filters need a permission that Olo doesn't ask for. The first
time you use Block in Gmail Too or Filters…, Mailroom explains it and opens Google's page.
Everything else works without it. Mailroom keeps that permission in the keyring, apart from Olo's
sign-in. Filters… can forget it, and it goes when the account leaves Olo. Mailroom never withdraws it at
Google, because that would sign Olo's own Mail and Calendar out too.

**Filters.** Mail ▸ Filters… lists what Gmail does with new mail, one account at a time, in plain words: which mail,
and what happens to it. Add, change and take away are there. Message ▸ Filter Mail Like This…
begins one from the mail that is open. Gmail can't change a filter, so Mailroom makes the new one
first and then takes the old one away. A filter that forwards mail is shown and can only be taken away.

**Read-only** is a switch on the same page and in the menu Mail. While it is on, nothing changes in
your accounts: no read mark, no label, no mail. It starts off, except in a build that asks for it. Each
account has the same switch for itself, in its menu on that page. The buttons for its mail are then off,
the foot of the window says why, and a new mail goes from another account.

**Email links.** When it opens, Mailroom looks where email links open on this computer. If that is
another app, the foot of the window says “Email links open in Google Chrome.” with Don’t Ask Again,
Not Now and Use Mailroom. Not Now is until Mailroom opens again. The line comes after everything
else the foot can say, and not in a window narrower than 560. Mail ▸ Email Links ▸ has Use Mailroom, and
Check When Mailroom Opens to turn the check off or on. The choice is the one in Olo's Preferences ▸
Default Applications, and it can be changed back there.

**Settings are in the menus**, as in Tickbox and Datebook. Only Accounts…, Signatures…,
Templates…, Groups… and Notifications… open a window.

## 10. Notifications

| Mail | At the start | Buttons |
| --- | --- | --- |
| Priority and People | “Mona Visser” “Cover, second round” and the first words | Reply, Done |
| More than two within a minute | “4 new mails”, with their senders | Show |
| Notifications and Newsletters | None | |
| New senders | None. The line in the inbox says it | |
| An invitation | Datebook tells of it. Mailroom does when Datebook isn't there, has that turned off, or hasn't done it after five minutes | Show, Done |
| Snooze that ends, no answer | “Back: Quote for the signs” | Show, Done |
| Send Later that couldn't go | “Not sent yet: Quote for the signs” | Send Now, Show |

They come with the window closed too. Each sender, group and account can differ.

**Olo's Mail beside it.** Both would notify. So on its first start Mailroom offers one step:
quit Olo's Mail with Mail ▸ Quit, and it stays quiet until you open it again. Leave Mail
ticked in Integrations: that tick also lets Olo fill in one-time codes from your mail, and
those keep coming with Olo's Mail closed.

A build that can't notify yet doesn't offer this.

## 11. When something is wrong

One line at the foot of the window, 30 high, only while it applies. Where it says Gmail here, it names the provider that
it is about: Fastmail, or the server, such as imap.boat.example.

| State | Line |
| --- | --- |
| Offline | “Offline. Last checked at 14:05.” |
| Offline, changes waiting | “Offline. 6 changes and 1 mail go to Gmail when you’re back.” |
| One account fails | “Harbour Studio: Gmail can’t be reached. Trying again in 1 minute.” with Try Now |
| Sign-in no longer accepted | “Harbour Studio: sign in again.” with Open Integrations |
| No keyring for this window, as on an Agent Screen, or a locked one | “There is no login keyring.” or “The login keyring is locked.” with Try Now. Other windows say nothing |
| The provider asks to slow down | Nothing for reading. “Older mail follows more slowly.” in Accounts |
| The provider refuses a change | What it was and why, with Try Again and Discard Change |
| Mail refused | “Not sent: Quote for the signs.” with Show |
| It isn't sure whether a mail went | “Did this go? Quote for the signs.” with Check, never a second mail by itself |
| A new version | See below |
| Read-only | “Read-only. Changes are off.” with Turn Off…, which asks first. For one account its name stands before it |

A mail that can't be drawn shows its plain text, with Try Again.

### New versions

Once a day Mailroom looks for a newer one, and there is no notification of it: the line waits until the
window is open. It comes before Read-only and the offer for email links, because those can stay for good.

| State | Line |
| --- | --- |
| There is one | “Mailroom 2026.12.25-7 is available.” with Later, What’s New and Install. Later is until the next day |
| There is one, and nothing tells whether this Olo is the one it was made for | The same line. Install asks first, see below |
| It looks, because someone asked | “Asking GitHub…” with Stop |
| It comes | “Getting Mailroom 2026.12.25-7… 40%” with Stop, then “Installing Mailroom 2026.12.25-7…” |
| It is there | The window goes on as the new one. Where it can't: “Mailroom 2026.12.25-7 is installed. Quit Mailroom and start it again.” |
| It didn't work | “Mailroom 2026.12.25-7 couldn’t be installed: the disk is full. Nothing was changed.” with Later and Try Again |

What is available isn't told in a window narrower than 560. The rest is, cut short.

Mail ▸ Check for Updates… looks at once and answers in a note, also when there is nothing new or GitHub
can't be reached. Check for Updates Automatically, below it, is the switch. A Mailroom that was built from source has
neither. One that its installer didn't put there has no Install.

An Olo that was built from source is known by its source, so nobody is asked anything. Only where nothing tells does
Install, in the line and in the note, ask first: “Does your Olo include release 2026.12.30?” and under it “Mailroom
2026.12.30-1 is made for it. Mailroom can’t tell, because your Olo was built from source. Without that release,
Mailroom may not work properly.” The buttons are Install and Cancel. Return, Escape and closing the question are all
Cancel, and Cancel leaves the line as it was.

When the new version's engine needs something that this computer lacks, a note says what, with the command
that installs it, before anything has changed. Install Anyway goes on without it: mail then shows as plain text.
Cancel leaves everything as it was, and is what Return, Escape and closing the note do.

## 12. Undo

⌘Z undoes each step: done, star, labels, move, delete, set aside, snooze, mute, a whole group
at once. Making, renaming or deleting a label itself can't. What was done to mail before a label got its new name still
can. Sending can be undone for its 10 seconds. Delete moves to Trash, where Gmail keeps it
for 30 days, and another provider as long as its own settings say. Only Trash itself has Delete Forever, which asks first.

## 13. Menus and keys

- **Mail**: About Mailroom, Check for Updates…, Check for Updates Automatically, Keyboard Shortcuts…, Single Keys…, New Mail ⌘N, Check Now ⇧⌘N, Accounts…,
  Signatures…, Templates…, Notifications…, Filters…, New Senders ▸, New Mail from Anywhere
  ▸, Email Links ▸, Read-only, Close ⌘W, Quit ⌘Q
- **Edit**: Undo ⌘Z, Redo ⇧⌘Z, Cut, Copy, Copy as Markdown ⌥⌘C, Paste, Paste Without Look ⇧⌘V, Select All
  ⌘A, Find… ⌘F, Find in This Mail… ⇧⌘F
- **Message**: Reply ⌘R, Reply to All ⇧⌘R, Forward, Done, Mark All Done, Star, Set Aside, Snooze…, Label…,
  Move…, Mark as Unread, Mute, Spam, Delete ⌘⌫, Make a Task, New Event…, Sender…, Show Source,
  Save as File…, Print… ⌘P. While writing also Send and Done ⌘Return, Send ⇧⌘Return, Send Later ▸,
  Attach Files…, Templates ▸, Discard Draft. In the window of a letter they are in **Mail**
- **Go**: Commands… ⌘K, Inbox ⌘1, Starred ⌘2, Set Aside ⌘3, Snoozed ⌘4, Drafts ⌘5, Sent ⌘6, All
  Mail ⌘7, Spam, Trash, Label… ⌘L, Add to Favorites, New Label…, Rename…, Delete…, Next, Previous, New Senders
- **Format**, while writing: Bold ⌘B, Italic ⌘I, Underline ⌘U, Strikethrough, Without Looks ⌘\,
  Always Show Fonts, Bulleted List ⇧⌘8, Numbered List ⇧⌘7, Quotation ⇧⌘9, Indent More ⌘], Indent Less ⌘[, Link… ⇧⌘K,
  Picture…
- **View**: List ▸, Open Mail ▸, Groups…, Sidebar ▸, Preview Lines ▸, Pictures ▸, Own Colours in
  the Dark, Expand All, Collapse All, Text Size ▸, Spacing ▸, Undo Send ▸, Animations, Single Keys ▸, Show Done

**A right click on a mail**, and “…” above it, have what is done often:

- Reply, Reply to All, Forward
- Done, Star, Set Aside, Snooze ▸, Mark as Unread
- Label…, Move…, Make a Task…, New Event…
- **Sender ▸**: Sender…, Unsubscribe…, Filter Mail Like This…, Block This Sender, Block in Gmail Too
- **More ▸**: Give This Mail Priority, Mute, Open in Its Own Window, Open in Gmail, Copy Link to This Mail,
  Show Source, Save as File…, Print…
- Spam, Delete

Move to Inbox and Accept This Sender are there when they can be used. Where a sender's mail goes, their
pictures and their notifications are in the sender's card. The menu Message and ⌘K have everything.

**Single keys are Gmail's**, as its own list gives them:

| Key | Does | Key | Does |
| --- | --- | --- | --- |
| R, ⇧R | Answer the sender, in a window | J, K | Older, newer conversation |
| A, ⇧A | Answer everyone, in a window | N, P | Next, previous message in it |
| F, ⇧F | Forward, in a window | O or Return | Open it |
| C, D | New mail | U | Back to the list |
| E, Y | Done | X | Select |
| [ and ] | Done, and to the previous or next | L, V | Label, move |
| S | Star | B, H | Snooze |
| M | Mute | ⇧T | Make a task |
| # | Delete | ! | Spam |
| ⇧I, ⇧U | Read, unread | Z | Undo |
| I | Priority, on and off | | |
| G, then I S B T D A L | Inbox, Starred, Snoozed, Sent, Drafts, All Mail, a label | / and ? | Search, all keys |

Four keys are Mailroom's own: **W** Set Aside, **I** Priority, **⇧E** New Event and **⇧S** the
sender's card. Gmail doesn't use them. **Y** and **H** are for who comes from Olo's own Mail, where Y
archives and H snoozes until tomorrow. Here H asks until when, as B does. Where a key stands beside a command, it is E or B.

**Or Spark's.** View ▸ Single Keys ▸ Like Spark takes the set “Spark Desktop” of the current Spark, as
[its help page](https://sparkmailapp.com/help/tips-tricks/use-keyboard-shortcuts) gave it on 2026-12-27.
These differ from Gmail's, and the rest stays as above:

| Key | Does | Key | Does |
| --- | --- | --- | --- |
| R | Answer everyone | ⇧R | Answer the sender |
| D | Star, where Spark pins | G | Set Aside |
| S | Snooze | U | Read or unread |
| → and ← | Next, previous conversation | P | Print |
| O, ⇧O | Collapse, expand all messages | / | The sidebar. Search is ⌘F |
| ⌘Return | Send | ⇧⌘Return | Send and Done |
| ⇧⌘E | Mark All Done: the group whose page, line or mail is chosen | ⇧N | Previous message in it. This one is ours |

G and another key go nowhere there; ⌘1 to ⌘7 do. → and ← don't open or fold a group, as they do with
Gmail's keys: Return does. What Spark has on ⌘ keys and Mailroom has on others stays Mailroom's.

Mail ▸ Single Keys… lists the keys of the set, and has the choice too. View ▸ Single Keys ▸ Single Keys Do
Things turns the letters off. What ⌘Return does goes with the set, also then. One table in
`app/src/single.rs` says what a key does and what the menus show.

## 14. Text size and spacing

Text Size (11 to 16) and Spacing (Compact, Standard, Roomy) are those of Tickbox and
Datebook. They change the sidebar, the list, the headers and plain mail. ⌥⌘+ and ⌥⌘− make the text
bigger and smaller, and ⌥⌘0 makes it as usual again. Preview Lines has
1, 2 or 3.

A designed mail keeps its own size. ⌘+ and ⌘− over it zoom that mail, and Mailroom remembers it
for the sender. Mail that is wider than the window is made to fit first.

## 15. Narrow and tiled windows

![A narrow window](pictures/narrow.png)

| Width | What shows |
| --- | --- |
| 1040 and more | Sidebar, list and mail |
| 760 to 1040 | The strip, list and mail |
| 480 to 760 | The strip and the list. A mail opens over it |
| Under 480 | The list alone. A button opens the sidebar over it |

The strip shows as many signs as fit in its height. Its last one, Labels and More, has them all.

It works down to Olo's smallest tile, 417 × 257. A letter gives way too. When it is narrow the
fonts, Templates and Send Later go. When it is low the signature becomes one line, with its first words, and the
tools, the files and the original go, so that one line of text always stays. The Format and Message menus have what
doesn't show, and all of it is still sent.

## 16. Light, dark and other looks

![Dark](pictures/dark.png)

Grounds, text and lines are Olo's palette roles. Label colours from Gmail go through
`olo_theme::readable`.

Plain mail follows the look. A designed mail keeps its own colours, also in the dark, because
repainting goes wrong too often. The moon in More darkens that one mail.

## 17. What moves

It takes a fifth of a second, and View ▸ Animations turns it off. From Olo 2026.12.29 on nothing moves
either while Reduce motion is on in Olo's Preferences ▸ Appearance.

- A conversation that is done slides out and the rows below it close up. ⌘Z slides it back.
- A group opens and folds in its place.
- A mail over the list comes from its row, and goes back to it.
- Mail that arrives while you look takes its place without moving the row you are on.
