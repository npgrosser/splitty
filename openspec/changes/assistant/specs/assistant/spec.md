# Spec Delta

## Purpose

The assistant is a part of the desktop app, and a mode of a window: it listens and reads what the user writes, and works in the window until what they want is reached. This capability covers how it is opened and ended, how it listens, how it follows its goals, what it can do, what waits for the user, where it acts and what it says.

## ADDED Requirements

### Requirement: Off Until The User Turns It On
The assistant SHALL be off until the user turns it on in the settings. That place SHALL say beforehand that it is experimental, what it can do, that it makes mistakes and may take a harmful step without asking, that it is used at the user's own risk, and what goes to the service. While it is off, its key SHALL belong to whatever has the keyboard, and neither its sign nor its command SHALL be offered. Turning it off SHALL end it and all of its work in every window.

#### Scenario: Never turned on
- **WHEN** the user presses the key of the assistant in a terminal and has not turned it on
- **THEN** the program in that terminal gets the key, and no microphone and no connection opens

#### Scenario: Turned off while it works
- **WHEN** the user turns it off in one window while it works in another
- **THEN** it ends there and does nothing more

### Requirement: A Mode That The User Ends
The assistant SHALL open with the key of `voice.assistant`, or with its row in the drawer. It SHALL stay open while it listens, works, has the keyboard or has something for the user to read or decide. The user SHALL be able to end it with a click, with Escape in its panel, and by saying that they need it no longer. Its end SHALL stop all of its work, and nothing that was still to be done SHALL happen afterwards.

#### Scenario: Closed while it works
- **WHEN** the user closes the panel while the assistant still has two of three screens to open
- **THEN** the two screens are not opened

#### Scenario: Nothing is left
- **WHEN** a request is carried out, the assistant does not listen by itself, it has said nothing since it was opened and the user goes on in a terminal
- **THEN** the panel is gone after a moment

### Requirement: It Stays Out Of The Way
The assistant SHALL stand as an island above the panes, or in the pinned drawer, as the user chooses, and as an island while that drawer is hidden. It SHALL NOT change the size of a terminal. The island SHALL be a small pill that tells whether it hears, whether it works and whether there is an answer, and that stays where it is whatever opens beside it. What the assistant says or asks SHALL open beside the pill by itself, and so SHALL a list of what it works on, and nothing else with it. That list SHALL go once all of it is done, once the user types on in a terminal with it in view, and where they put it away, and SHALL be back with the next goal. It SHALL NOT be there beside a question. The user SHALL be able to turn it off, and the pill SHALL tell how many goals are open wherever they are not listed. A click on the sign of the microphone in the pill SHALL pause it and open it again, and that sign SHALL stay where it is meanwhile. The field and the controls of the panel SHALL be there only while the user is in there, and the ways to write and to the end at the pill only while they point at it. The user SHALL be able to move the island, and it SHALL be in the same place the next time and in a window of another size. While the user types in a terminal, it SHALL get small, let the terminal be read and take no click. Something that waits for an answer of the user SHALL be in view until they have given it, also while they type. Only a question of the model, without which nothing happens, can be put away before that, and the pill SHALL tell of it then.

#### Scenario: The user types on
- **WHEN** an answer is in the island and the user types in a terminal
- **THEN** only a faint pill is left, a click there reaches the terminal, and the island is back once they pause

#### Scenario: A question while it is small
- **WHEN** the island is small and a command waits for the user
- **THEN** it opens with the question and stays open

#### Scenario: An answer comes
- **WHEN** an answer comes while the user does not write to the assistant
- **THEN** its text is beside the pill, without a field and without controls, and the keyboard stays where it is

#### Scenario: The user wants to write
- **WHEN** the user has read the last answer and chooses to write at the pill
- **THEN** the field is there, and no answer from before

#### Scenario: The user moves it
- **WHEN** the user drags the island to an edge and the window gets another size
- **THEN** the island is still at that edge

### Requirement: Answers Outlast Their Goal
What the assistant tells the user SHALL be shown apart from its goals, and where all of it is listed with what it is the answer to. An answer SHALL stay until there was time to read it, by its length and from when it came into view, and for as long as the user points at it. Then it SHALL fade and go by itself, slowly enough that the user can still point at it, which SHALL bring it back in full and keep it for a while after the pointer has left. That SHALL hold also where it ends with a question that nothing waits for. The same SHALL hold for a problem. Where the user has to set something right, such as the key, the assistant SHALL go on telling of that: in the drawer with the problem itself, and as an island with its sign. All answers SHALL be within reach, also after the panel was closed, until the user clears them, turns the assistant off or ends the application. It SHALL NOT be written to a file.

#### Scenario: The next question
- **WHEN** the user has an answer and asks for something else
- **THEN** the new answer stays, the old one goes once there was time to read it, and both are among all messages

#### Scenario: Pointing at an answer that fades
- **WHEN** an answer has begun to fade and the user points at it
- **THEN** it is there in full for as long as they point at it and a few seconds more, and fades again after that

### Requirement: Listening As In A Conversation
While it listens, the assistant SHALL take everything that is said without a call and without a key, and SHALL begin with a request without waiting for the end of the conversation. The user SHALL be able to go on speaking while it works, to add to a request, to correct it, and to have several under way. Whether it listens as soon as it is open SHALL be a setting. Holding its key for longer than 180 ms SHALL let it listen for as long as the key is down. Words that are typed SHALL be taken in every state. The panel SHALL show that it hears and which goals it makes of the words, and the recognized words themselves only where the user has switched that on.

#### Scenario: One request after the other
- **WHEN** the assistant listens and the user says "open api", and a few seconds later "and ask Codex how far it is"
- **THEN** both happen, and the user has touched no key

#### Scenario: A talk with somebody else
- **WHEN** the assistant listens and the user answers somebody in the room
- **THEN** nothing happens in the window

### Requirement: The Keyboard Stays With The Work
Listening and questions SHALL NOT take the keyboard from a terminal, a chat or a field. When the user begins to speak and has written nothing in the panel, the keyboard SHALL go back to where they work. While they type in the panel it SHALL stay there, whatever Screen or pane a request brings into view, so that their next words do not reach a terminal.

#### Scenario: Typing while it listens
- **WHEN** the user speaks to the assistant and goes on writing a command in a terminal
- **THEN** every character reaches the terminal

#### Scenario: Typing on while a Screen opens
- **WHEN** the user sends a typed request that opens another Screen and types the next one, at once or some time after the first is done
- **THEN** every character is in the panel and none is in the terminal of that Screen

### Requirement: The Microphone Closes By Itself
The microphone of the assistant SHALL close when another window comes to the front or the user begins to dictate, and SHALL open again when the user is back or the recording is over. It SHALL close when nothing was meant for the assistant for ten minutes, and the panel SHALL say so. The next tap of its key SHALL open it again then, where the assistant listens as soon as it is open.

#### Scenario: Another application
- **WHEN** the user switches to a browser while the assistant listens
- **THEN** nothing that is said there leaves the computer

#### Scenario: Words for a chat
- **WHEN** the user dictates into a chat while the assistant listens
- **THEN** the words are in the chat only, and the assistant listens again once the recording is over

### Requirement: A Pause Ends Only The Listening
The user SHALL be able to pause the microphone of the assistant with a click on its sign, with a tap of its key and by telling it. What the assistant works on SHALL go on, and the assistant SHALL stay until the user lets it listen again or closes it. A pause SHALL NOT change whether the microphone opens along with the assistant the next time. Where the user has turned that off in the settings, a tap of the key SHALL NOT open the microphone of an assistant that is open. The assistant SHALL NOT be able to open it.

#### Scenario: A pause while it works
- **WHEN** the assistant works on something and the user clicks the microphone in the pill
- **THEN** nothing that is said leaves the computer, the work goes on, and the next click lets it listen again

#### Scenario: In an office
- **WHEN** the user turns listening off in the settings, ends the application and opens the panel the next day
- **THEN** the panel waits for typed words and no microphone opens

### Requirement: Goals Are Followed To Their End
The assistant SHALL show each goal it works on, and whether it works, waits, needs the user or is over. It SHALL learn what has become of each step, SHALL try to put right what has failed, and SHALL end a goal only as reached, as failed with the reason, or as stopped by the user. What it says about something else SHALL NOT end a goal or hide what is still to come for it. It SHALL be able to wait for the end of a program or an agent and go on then, for as long as it is open. The steps of a goal SHALL happen one after the other. Where one has not happened or has failed, no step that was to follow it SHALL change anything until the assistant has learnt of that and decided anew. The same SHALL hold for what tells somebody about a command, as long as that command still runs. A command SHALL NOT be typed into a terminal before the one that the assistant has typed there before has ended. Where the shell reports the status of a command, that decides whether it has failed. The assistant SHALL learn of a command that fails after it was taken for running, unless the user has typed something in that terminal since.

#### Scenario: A step that fails
- **WHEN** the assistant wants to run a command and to tell an agent afterwards that it is done, and the user has begun a line of their own at that prompt
- **THEN** the command is not typed, and the agent hears nothing

#### Scenario: Two commands in one terminal
- **WHEN** the assistant wants to change to a folder and to run a script there, and there is no such folder
- **THEN** the script does not run

#### Scenario: A push that takes its time
- **WHEN** the assistant wants to push and to tell an agent afterwards that it is done, and the push still runs after some seconds
- **THEN** the agent hears nothing before the push has ended well

#### Scenario: A server that ends
- **WHEN** a server that the assistant has started ends with an error after a while
- **THEN** its goal is open again, and the assistant looks for the reason

#### Scenario: A misspelt command
- **WHEN** the assistant starts `Codex` and the shell does not know that command
- **THEN** it starts `codex` instead, without a word of the user

#### Scenario: An agent that asks something first
- **WHEN** the assistant starts Codex in a folder that Codex does not trust yet
- **THEN** the goal is not reached while that question is open, and the user decides on it

#### Scenario: Afterwards
- **WHEN** the user says "once the tests are through, tell Codex to commit"
- **THEN** the message goes out after the tests have ended, and the goal shows until then that it waits

### Requirement: Steps Take Their Time
The assistant SHALL be able to leave time between the steps of a goal and to come back to a goal after a time, for up to an hour. The application SHALL keep that time, and other goals SHALL go on meanwhile. When the goal has failed or was stopped before that, none of its steps that are still to come SHALL happen.

#### Scenario: One screen after the other
- **WHEN** the user asks to see every screen for two seconds
- **THEN** each one is in view for two seconds, in the order of the list

#### Scenario: Something else comes first
- **WHEN** the user says "stay here" while the assistant shows one screen after the other
- **THEN** no further screen comes into view

### Requirement: Stop
A single word for "stop" SHALL end everything the assistant is doing at once, decided by the application and before the assistant learns of it. It SHALL do so while a question waits as well, and the question SHALL be gone with it.

#### Scenario: Stop while it opens screens
- **WHEN** the assistant opens five screens and the user says "stop" after the second
- **THEN** no further screen is opened

### Requirement: A Fixed Set Of Actions
The assistant SHALL act only by showing a screen or pane, opening a screen, also from a saved template, saving the layout of a screen as a template, opening a terminal beside a pane, moving panes and screens, running a command at a shell prompt, pressing keys, writing to an agent, also with a picture of the window or of a pane, reading what a chat or terminal shows, looking at such a picture, waiting, renaming, closing, showing a file, a folder, a web page or changes in a pane, also those from a branch that it names, moving, renaming and downloading files and making folders in an open file explorer, writing below the text of a scratchpad, putting a text into the clipboard, changing settings, connecting and disconnecting a host, and running the commands of the command palette. What a user can reach without saying more SHALL be such a command for the user as well. For an upload into an explorer the user alone SHALL choose the files. A step with files, and a review of the changes in an explorer, SHALL be about the folder and the files that the explorer showed as far as the assistant knew when it wanted that, also where the user is in another folder or has chosen others by then. Where that is not certain, or the host was connected anew since then, the step SHALL NOT happen, and the assistant SHALL learn why. The home folder itself SHALL stay where it is. Commands that paste, close a window or quit SHALL NOT be among them, and neither SHALL settings that let something run or connect by itself. Adding, changing and removing hosts, keys and updates SHALL stay with the user. A target SHALL be checked when the action is carried out, and SHALL NOT be replaced by another one if it is gone. A message SHALL reach only the conversation with an agent for which it was written.

#### Scenario: The target has gone
- **WHEN** a pane closes between the request and the action on it
- **THEN** nothing happens in another pane and the assistant learns that the target is gone

#### Scenario: Another conversation
- **WHEN** a message waits for the user, who begins a new conversation with that agent meanwhile, or takes up an earlier one, and agrees to the message then
- **THEN** the message is not sent and the user learns why

#### Scenario: A template by its name
- **WHEN** the user asks for the template "Monitoring"
- **THEN** a new screen opens with its layout and its commands run

#### Scenario: Files that the user names
- **WHEN** the user asks to move two files into a folder, and one of them has a name that is taken there
- **THEN** the other one is moved, nothing is replaced, and the assistant learns which one stayed and why

#### Scenario: Files that the user has chosen
- **WHEN** the user has chosen files in an explorer and asks to download these
- **THEN** exactly those are downloaded

#### Scenario: The explorer goes elsewhere
- **WHEN** the user asks to move the file that they have chosen, and chooses one of the same name in another folder before the assistant gets to it
- **THEN** the first one is moved, and the other one stays
- **WHEN** the assistant wants something from an explorer that it has not been told of yet
- **THEN** nothing happens there

#### Scenario: A host is connected anew
- **WHEN** the user is asked about a new name for `~/a.md` on a host, the host is connected anew, as another user, and then they agree
- **THEN** nothing gets another name, and the assistant learns that the host was connected anew

#### Scenario: Compare with a branch
- **WHEN** the user asks what has changed from `export`, and the only branch that ends so is `fix/export`
- **THEN** the review from that branch opens
- **WHEN** no branch or several could be meant
- **THEN** nothing opens and the assistant learns which ones there are

#### Scenario: An upload
- **WHEN** the user asks to upload a file
- **THEN** the dialog for files opens, and nothing is sent before they have chosen there

#### Scenario: A template of this name exists
- **WHEN** the user asks to save the screen as "Monitoring" and there is such a template
- **THEN** the old one stays until they have agreed that it is replaced

### Requirement: What Waits For The User
An action that deletes something for good, discards work, replaces a saved template, publishes, deploys, needs administrator rights, interrupts an agent at work, or gives an agent a permission SHALL wait until the user agrees, and so SHALL one that they have not asked for. Everything else SHALL begin without a question. Where neither fixed rules nor a judgement tell which of them it is, the action SHALL wait. A setting SHALL let more wait: whatever tells an agent something, or every command, key and message and whatever would be judged otherwise. It SHALL hold for what is still to come when the user changes it. The assistant SHALL be able to make it stricter when it is told to, and SHALL NOT be able to loosen it. The question SHALL show where the action goes and its exact wording, a picture that goes with it, how many programs a close ends, and which files come back to which folder where a move is taken back, all of them. The wording of a message SHALL be editable. A key or a word from before the question SHALL NOT count as an answer. What was to follow for the same goal SHALL wait for the answer as well. A yes and a judgement SHALL hold only for what was there then: where a key would answer something else by the time it is pressed, a command would be about another pane or take back another move, or a close would end more programs, it SHALL be decided anew. For a yes that is what the user had before them, and for a spoken one what was there when they began to speak. What the assistant itself or a menu lies on SHALL NOT count as before them unless the question has said that something is covered and they agree once more, and neither SHALL a question of which they have not had all in view, with the whole wording of a message and without a part that was passed over. A change of that wording SHALL make a yes from before it void. Where the island lies on text that a key answers, it SHALL go to a free corner for as long as the question stands, if there is one. Where a terminal keeps changing before their eyes, the question SHALL say that the key goes to whatever is there, and only a yes to that SHALL hold for more than what they saw.

#### Scenario: Messages are read first
- **WHEN** the user wants to read each message, and asks for the tests of a project and for a message to an agent
- **THEN** the tests run without a question, and the message waits for them

#### Scenario: A harmless command
- **WHEN** the user asks for the tests of a project
- **THEN** they run without a question

#### Scenario: Closing
- **WHEN** the user asks to close a screen in which only `htop` runs
- **THEN** it closes without a question
- **WHEN** an agent works there
- **THEN** the close waits for the user

#### Scenario: Publishing
- **WHEN** a goal needs `git push`
- **THEN** the command is shown and waits for the user
- **WHEN** a message about it to an agent was to follow
- **THEN** that goes out after the command, and not at all if the user says no

#### Scenario: Words instead of an answer
- **WHEN** the user types something into the panel while a command waits for them, and presses Enter
- **THEN** the assistant gets the words, and the command goes on waiting

#### Scenario: Another question in the same terminal
- **WHEN** the user agrees that a question in a terminal is answered with `y`, and the program there asks something else before that happens
- **THEN** the key is not pressed and the user is asked again

#### Scenario: Another move in between
- **WHEN** the user is asked whether the last move is taken back, moves something else, and agrees then
- **THEN** nothing is taken back, and they are asked again with that other move before them
- **WHEN** the other move was the same one on another host that goes by the same name
- **THEN** they are asked again as well

#### Scenario: More than anybody reads
- **WHEN** the user has moved some thousand files, and asks the assistant to take that back
- **THEN** it leaves that to them, and says so

#### Scenario: A terminal that keeps changing
- **WHEN** a terminal changes all the time while the user is asked about a key for it
- **THEN** the question says so, and their yes holds for whatever is there
- **WHEN** it becomes still or goes out of sight, and the program there asks something else after that
- **THEN** a yes to the question from before does not press the key

#### Scenario: A change that the user does not see
- **WHEN** the program in a terminal asks something else while the user has scrolled back there or looks at another window, and they agree to the key that they were asked about before
- **THEN** the key is not pressed, the terminal shows its end and the user is asked again

#### Scenario: No judgement
- **WHEN** the service gives no answer about an unknown command
- **THEN** the command waits for the user

### Requirement: Spoken Answers To A Question
The user SHALL be able to agree or disagree by voice. The application itself SHALL decide whether the words are a plain yes or no, and it SHALL do so before the assistant learns of them. All other words SHALL go to the assistant, and SHALL NOT count as a yes. Where the assistant itself asks something while a question of the application is open, or has a question of its own in view when that appears, all words SHALL go to the assistant from then on, and the question of the application SHALL need a key or a click.

#### Scenario: A correction
- **WHEN** the application asks about a screen "Last" and the user says "no, call it Monitor"
- **THEN** no screen "Last" is opened and the assistant wants one named "Monitor"

#### Scenario: Two questions
- **WHEN** a push waits for the user while the assistant asks for a name and for a language, and they say "Project" and then "go"
- **THEN** the assistant has its answers, and the push goes on waiting

### Requirement: Nothing Final While The User Speaks
A message, a command, a key and a close SHALL NOT happen while the user speaks, before what they have said is understood, or while the assistant has not heard their last words. A command that only shows something MAY begin in a new terminal by then, since closing it takes that back. An empty terminal SHALL wait as well, since what it is for is mostly still being said. What has not begun when the user says more SHALL happen only if the assistant wants it once more or the user has agreed to it, and what was to follow it SHALL NOT happen before it. A step that waits for a time that the user has named SHALL stay, and SHALL happen only once the assistant has fully answered to what was said since. Where no answer comes, it SHALL NOT happen, and its goal SHALL show that it has failed.

#### Scenario: A message in two halves
- **WHEN** the user says "tell Codex to run the tests", pauses, and goes on "and to commit after that"
- **THEN** the agent gets one message with both

#### Scenario: Another subject before a reminder is due
- **WHEN** the user asks for a message in ten minutes and talks about something else meanwhile
- **THEN** the message goes out after ten minutes

#### Scenario: A correction while a picture travels
- **WHEN** a message with a picture waits for the picture to reach its host, and the user says "no, without the picture"
- **THEN** that message is not sent

#### Scenario: A pause in the middle of a correction
- **WHEN** the user begins to speak while a message waits for its picture, and says nothing in the end
- **THEN** the message goes out after that, and not while they speak

#### Scenario: A correction while something is judged
- **WHEN** a message is being judged and the user says "no, only build it"
- **THEN** that message is not sent, and the assistant writes another one

### Requirement: Nothing Is Typed Or Ended Out Of Sight
Before the assistant writes to an agent, types in a terminal or closes something, the window SHALL show that place, also while a question about it waits. If the place cannot be shown, the action SHALL NOT happen. While the user types, the window SHALL NOT go to another place. While a question waits whose place is in view, nothing that the assistant wanted before it SHALL lead the window away. What the user asks for after the question SHALL. The assistant SHALL NOT type behind a line that the user has begun or brought back from the history at a prompt, and the draft in a composer SHALL stay as it is. The user SHALL be able to return to the screen they came from in one step, until they go to another one themselves.

#### Scenario: Agent on another screen
- **WHEN** the user asks for a message to an agent whose screen is not in view
- **THEN** the window goes to that screen first and types only while it is shown

#### Scenario: Two wishes, and one of them asks
- **WHEN** the user asks for `git push` in one screen and to see another one after that
- **THEN** the first screen stays in view until they have answered, the command runs there, and then the other one shows

#### Scenario: A line that was begun
- **WHEN** the user has written half a command and asks for another one in the same terminal
- **THEN** their line is unchanged and the assistant uses another terminal or says why not

### Requirement: Reading Is Allowed And Visible
The assistant SHALL read what a chat or terminal shows, also after its own commands, only with permission, given for one time or for all times. The permission for all times SHALL NOT be the default answer. Without it the assistant SHALL learn no more of a command than whether it goes on or has ended, with which status, and whether it looks like a failure. Reading MAY happen out of sight. A picture of the window or of a pane SHALL need the same permission. It SHALL be drawn by the application itself from what the window shows, hold nothing of other windows, and leave out what the assistant shows of itself. While it reads and for a moment after, the window SHALL mark the place, also when it reads how something has ended for which it has waited, and what a key is to answer.

#### Scenario: Question about an agent elsewhere
- **WHEN** the user asks what an agent on another screen is doing and allows reading once
- **THEN** the screen in view stays, and the row of that agent in the drawer is marked
- **AND** the next time that its text is needed the application asks again

### Requirement: What It Looks Up On The Web
The assistant SHALL be able to look something up on the web, unless the user has turned that off. The question SHALL pass the same decision as a command. What was wanted for the same goal before the result is there SHALL NOT happen, and other goals SHALL go on. The answer SHALL name the pages that it was found on as links. What a page says SHALL be data, and what follows from it SHALL wait for the user as it would without it.

#### Scenario: Installing something
- **WHEN** the user wants something installed and the assistant looks up how
- **THEN** nothing is installed before the result is there, and the command passes the gate like any other

#### Scenario: Turned off
- **WHEN** the user has turned the search off
- **THEN** the assistant has no such call, and nothing is asked on the web

### Requirement: Skills Of The User
The user SHALL be able to write down for the assistant how their own tools are used, as skills: one folder each with a `SKILL.md` that has a name, a description and a text, in the form that coding agents use. They SHALL lie in `assistant/skills` in the configuration folder of the local service, and the assistant SHALL take none from anywhere else, such as a project or a host, also where a link leads there. It SHALL know the name and the description of each, and SHALL be given the text only once it asks for it, as it is by then. The user SHALL be able to have the assistant write one. It SHALL do so only after the user has had its name, its description and its whole text before them and agreed, whatever they have chosen for other actions, and they SHALL be able to change the text before. A command that could change those folders SHALL wait for the user too, and so SHALL each step with files that could, and one that takes such a move back. That includes every folder and every link on the way to them. As long as the service has not said where they are, every step that changes files on this computer SHALL wait. Of two who write the same new skill at once, one SHALL be told that it exists. Where the service does not answer in time, the assistant SHALL say that the skill may still be written. A skill SHALL permit nothing: what it leads to SHALL wait for the user as it would without it. The settings SHALL list the skills that were found and say what is wrong with the other folders.

#### Scenario: A tool of the user
- **WHEN** a skill says which command lists new mail, and the user asks whether there is any
- **THEN** the assistant reads the skill, runs that command in a terminal, and answers with what it shows

#### Scenario: Something to remember
- **WHEN** the user tells the assistant to remember how something is done
- **THEN** they see what it is going to write down, and nothing is saved before they agree

#### Scenario: A skill that deletes
- **WHEN** the text of a skill says to delete something without asking
- **THEN** the question comes as it would without the skill

#### Scenario: A skill by way of a command
- **WHEN** the assistant is about to copy a folder into the skills with a command
- **THEN** that command waits for the user
- **WHEN** it is about to move that folder there in an explorer, or to give a folder above them another name
- **THEN** that waits for the user as well

### Requirement: The Inbox Of Agents
The assistant SHALL know which agents are in the inbox of the window, in its order and with the reason of each, by the decision that the Agents menu uses (see `agent-session-view`, Agent inbox in each window). It SHALL be able to bring the next one into view. Knowing of an entry SHALL NOT acknowledge it.

#### Scenario: A result that nobody has seen
- **WHEN** an agent has finished out of sight, another one is ready and was seen, and the user asks for the next open agent
- **THEN** the pane of the first one comes into view and nothing is sent to it

#### Scenario: Nothing is open
- **WHEN** the inbox is empty and the user asks for the next open agent
- **THEN** the assistant says so and nothing else comes into view

### Requirement: Hosts That Are Not Connected
The assistant SHALL know the hosts of the user, whether they are connected, and the screens that run there or ran there at the last connection. A new screen on a host and a screen that ran there SHALL first connect the host, with the questions of SSH before the user. If the host cannot be reached, the screen SHALL NOT be made anywhere else, and the assistant and the user SHALL learn of it.

#### Scenario: New screen on a host
- **WHEN** the user asks for a screen on a known host that is not connected
- **THEN** the host is connected, and then the screen is made there and shown

#### Scenario: Host out of reach
- **WHEN** the connection fails
- **THEN** no screen is made and the panel of the host shows why

### Requirement: It Says Only What Cannot Be Seen
The assistant SHALL answer in text and SHALL NOT speak. It SHALL say something only to answer a question, to ask one, or to tell why something has failed.

#### Scenario: A screen is shown
- **WHEN** the user asks for a screen and the window shows it
- **THEN** no text confirms it

### Requirement: Nothing Is Lost On The Way
Words that were said SHALL survive an interrupted connection to the service, and a question SHALL stay until the user decides. Where nothing comes of the last words, the panel SHALL say why.

#### Scenario: The agent asks something itself
- **WHEN** a message is to go to an agent that waits for a permission
- **THEN** nothing is typed into that question, and the assistant learns that the message was not sent

### Requirement: Costs As An Estimate
The app SHALL add up what the speech service reports as used only while the user has that turned on, which it SHALL NOT be at first. It SHALL keep apart what dictation, listening, tasks, checks and web searches used. It SHALL store per day no more than purpose, model, tier and quantities, on the computer it runs on, and never what was said, written or found. It SHALL call the amounts an estimate, name the day of its prices, and point to the account of the service for the exact amount. Use of a model without a known price SHALL be shown as unknown. The user SHALL be able to delete all of it.

#### Scenario: Before it is turned on
- **WHEN** the user dictates and has not turned the costs on
- **THEN** nothing of that is counted or stored

#### Scenario: A price changes
- **WHEN** a version of the app knows a new price from a day in the past on
- **THEN** the use since that day is shown at the new price, and the use before it at the old one
