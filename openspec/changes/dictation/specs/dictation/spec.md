# Spec Delta

## Purpose

Dictation writes spoken text into the text field or terminal that has the keyboard. This capability covers when the microphone is open, where the text goes, which service hears it and what is kept.

## ADDED Requirements

### Requirement: The User Starts And Ends A Recording
A recording SHALL start only when the user presses the key of `voice.dictate`, runs that command from the palette or clicks a microphone button. A key held for longer than 300 ms SHALL record until its release. A shorter press, the palette and the button SHALL record until the command runs again. Escape during a recording SHALL discard it and its text, and so SHALL Escape in the text field that waits for the text. In a terminal that waits for it, Escape is a key like every other. The application SHALL run one recording at a time. The next one MAY start while the text of the last is on its way, and the texts SHALL be written in the order in which they were spoken.

#### Scenario: Held key
- **WHEN** the user holds the key, speaks for three seconds and releases it
- **THEN** the recording ends with the release and its text is inserted

#### Scenario: Tapped key
- **WHEN** the user taps the key, speaks, and taps it again
- **THEN** the recording runs from the first tap to the second

#### Scenario: Discarded
- **WHEN** the user presses Escape during a recording
- **THEN** the provisional text disappears, the target holds what it held before, and the audio is dropped

#### Scenario: Speaking on at once
- **WHEN** the user ends a recording, starts another at once, and the service answers the second one first
- **THEN** both texts are inserted, and the first one comes first

#### Scenario: A second recording
- **WHEN** a recording runs in one window and the user starts one in another window
- **THEN** the first one ends as if the user had stopped it

### Requirement: Other Ends Of A Recording
A recording SHALL end as if the user had stopped it when its window loses the focus, when the user types into its target, when the microphone or the target is gone, and after five minutes.

#### Scenario: Focus lost with the key held
- **WHEN** the user holds the key and another application takes the focus
- **THEN** the recording ends, the microphone closes, and the text spoken until then is inserted

#### Scenario: Typing into the target
- **WHEN** the user types a character into the text field that receives the dictation
- **THEN** the recording ends, the character follows the words shown so far, and the final text takes the place of these words unless the user has changed them

#### Scenario: Forgotten recording
- **WHEN** a tapped recording runs for five minutes
- **THEN** it ends, its text is inserted, and the window says why it ended

### Requirement: Text Goes Where The Recording Started
The target SHALL be the text field or terminal that has the keyboard when the recording starts. If something else has it, such as a button, it SHALL go back to the active pane, whose composer or terminal is the target then. The text SHALL go to that target even after the keyboard has moved on, and in a chat to the draft of the conversation that was on display. If the target is gone or does not take the text, the window SHALL offer it for copying and SHALL NOT put it elsewhere. A terminal that a chat shows for a question of its agent SHALL NOT be a target, since the chat decides what such a question gets. One that gets into a chat or into another window while a text is on its way SHALL be lost to that text, also when it is back before. Without a target nothing SHALL be recorded.

#### Scenario: Another screen before the text is final
- **WHEN** the user ends a dictation into a chat and switches to another screen before the final text arrives
- **THEN** the text is in the draft of that chat and nowhere else

#### Scenario: Pane closed meanwhile
- **WHEN** the pane of the target closes before the final text arrives
- **THEN** a notice offers the text for copying and no other pane receives it

#### Scenario: Another conversation in the same chat
- **WHEN** the user clicks the send button during a dictation and the chat shows another conversation before the text is final
- **THEN** the text is in the draft of the first conversation, the draft of the other one is unchanged, nothing is sent, and the window says so

#### Scenario: Nothing takes text
- **WHEN** the active pane shows a picture, no text field has the keyboard, and the user presses the key
- **THEN** the microphone stays closed and the window says where dictation works

### Requirement: What Follows The Words Stays Behind Them
Whatever the user enters into the target after the recording has begun SHALL end up behind the words, however late their text arrives. The program in a terminal SHALL get the text first and then what was entered, in its order. An Enter that has waited SHALL be dropped together with everything after it where something before it is missing in the line by then, or got there in another order: a text that did not come or was not taken, a file whose path came after what follows it or is still to come, or what was dropped earlier. That SHALL hold until the user has decided about such a text, or has pressed Enter or Ctrl+C with nothing on its way. Whatever is dropped, the window SHALL say so. Ctrl+C in that terminal SHALL reach the program at once and discard all text and input that is on its way there.

#### Scenario: Typing on in a terminal
- **WHEN** the user dictates "echo hello", ends the recording, and types `!` and Enter before the text is final
- **THEN** the program receives `echo hello`, `!` and Enter

#### Scenario: Typing before the first word shows
- **WHEN** the connection is slow and the user dictates "hello" into an empty composer and types `!` before any word appears
- **THEN** the draft is `hello!`

#### Scenario: What was pasted over a selection
- **WHEN** the user selects `test`, dictates "hello", and pastes `testing` over the selection before any word appears
- **THEN** the field holds `hello testing`

#### Scenario: Stop
- **WHEN** two dictations are on their way to a terminal, the user presses Enter and then Ctrl+C
- **THEN** the program receives Ctrl+C and nothing else

#### Scenario: The text does not come
- **WHEN** the user types `!` and Enter into a terminal and the service fails before the text is final
- **THEN** the program receives `!` and no Enter

#### Scenario: The text before it does not come
- **WHEN** a dictation into a terminal has failed, and the user dictates "echo hello" there and presses Enter before the text is final
- **THEN** the program receives `echo hello` and no Enter, and the window says so

### Requirement: Secrets Are Not Dictated
A text field that hides its text, such as one for a password or a key, SHALL NOT be a target. While it has the keyboard, the command SHALL record nothing and say why.

#### Scenario: Question for an SSH password
- **WHEN** the window asks for the password of a host and the user presses the key of `voice.dictate`
- **THEN** the microphone stays closed and the field stays unchanged

### Requirement: Provisional Text
While the user speaks, the window SHALL show the words recognized so far, marked as provisional: in a composer and a terminal at the place where they will go, and for any other text field beside it, since such fields save or search by themselves. The final text SHALL replace them. Provisional text SHALL NOT reach a program, be sent or be stored. If the final text does not come, the provisional one SHALL leave its place, and the window SHALL keep it on display and offer to insert it as it is.

#### Scenario: Speaking into a terminal
- **WHEN** the user dictates into a terminal
- **THEN** the words show at its cursor while the program receives no input, and the program receives the final text once after the end

#### Scenario: A corrected word
- **WHEN** the service first reports `reconnect text` and finally `Reconnect-Test`
- **THEN** the text field holds only `Reconnect-Test`, and one undo removes the dictated text

#### Scenario: A field that saves by itself
- **WHEN** the user types into the scratchpad and dictates before the pad has saved that
- **THEN** the pad saves what was typed and no word of the dictation before its text is final

#### Scenario: Words that never became final
- **WHEN** a composer shows words, the service fails, and the user presses Enter
- **THEN** no message contains these words

### Requirement: Dictation Sends Nothing By Itself
Dictation SHALL only insert text. It SHALL NOT send a message, press Enter or run a command, whatever was said. In a chat, Enter, the send button and every other way to send SHALL end the recording and send the message once the text is final, once per press, however long the key is down. In a terminal and in any other field, Enter during a recording SHALL end the recording and do nothing else. An Enter after the end SHALL act once the text is final in a chat and a terminal, and SHALL do nothing until then in any other field of one line. If the message changes in any way until then, also by an unfinished input or a picture that is taken out, it SHALL stay in the composer and the window SHALL say so.

#### Scenario: Enter while speaking into a chat
- **WHEN** the user presses Enter during a dictation into a composer
- **THEN** the recording ends, and one message goes out with the final text, also while the key repeats

#### Scenario: Reading before sending
- **WHEN** the user ends a dictation into a composer with the key of dictation
- **THEN** the final text stays in the draft until they send it

#### Scenario: Enter while speaking into a terminal
- **WHEN** the user presses Enter during a dictation into a terminal
- **THEN** the recording ends, the text is at the prompt, and nothing has run, also while the key repeats

#### Scenario: Another message in the meantime
- **WHEN** the user clicks the send button, deletes the words and writes something else before the text is final
- **THEN** no message goes out and what they have written stays in the composer

#### Scenario: A spoken command
- **WHEN** the user says a sentence that ends with "and press Enter" into a terminal
- **THEN** the words are at the prompt and nothing has run

### Requirement: Text For A Terminal
A terminal SHALL receive the final text as one paste, in the program's bracketed paste mode where it is on. Control characters SHALL be removed and line breaks SHALL become spaces, so that the text cannot act as keys.

#### Scenario: Control characters from the service
- **WHEN** the final text contains a carriage return and an escape sequence
- **THEN** the terminal receives the text with a space for the carriage return and without the escape character

### Requirement: Speech Service And Key
Dictation SHALL use the transcription service of OpenAI with a key the user has entered. Without a key, the command and the button SHALL open the page where it is entered and SHALL NOT record. That page SHALL say what is sent and to whom. The user SHALL be able to replace and remove the key.

#### Scenario: First use
- **WHEN** no key is stored and the user clicks the microphone button
- **THEN** the page for the key opens, the microphone stays closed, and no connection is made

#### Scenario: Rejected key
- **WHEN** the service refuses the key at the end of a recording
- **THEN** the window says that the key was refused, leads to the page, and keeps the recording for another attempt with another key

### Requirement: Spoken Languages
The user SHALL be able to name the languages to expect. The default SHALL be the language of the system and English.

#### Scenario: German with English terms
- **WHEN** the languages are German and English and the user says a German sentence with English tool names
- **THEN** the service is told both languages and the sentence is not translated

### Requirement: Names As Hints
While a setting that is on by default allows it, a recording SHALL give the service the names the user may speak: screens, hosts and titles of agent sessions in the window, at most 100, each on one line of at most 60 characters. A host SHALL be named without the account on it. No other content of the workspace SHALL be sent. With the setting off, no name SHALL be sent.

#### Scenario: Title with characters the service refuses
- **WHEN** a program sets a title with a line break, `<` and 200 characters
- **THEN** the hint is one line without `<`, cut at 60 characters, and the recording works

#### Scenario: Hints off
- **WHEN** the setting is off and the user dictates
- **THEN** the service receives audio and languages and no name

### Requirement: Recordings Are Not Kept
Audio SHALL stay in memory and be dropped once its text has arrived or the recording is discarded. If the service fails during a recording, the recording SHALL go on, the window SHALL say so, and the whole recording SHALL be sent again at its end. If it fails after the end, the window SHALL keep the recording, also beside later ones, and offer to send it again or to discard it, until the user decides or the application ends. Audio and recognized text SHALL NOT be written to a file or a log.

#### Scenario: Connection lost while speaking
- **WHEN** the connection breaks during a dictation of 40 seconds and the user speaks on and ends it
- **THEN** the whole recording is sent again without another step, and its text is inserted

#### Scenario: The service stays away
- **WHEN** no connection succeeds after the end of a recording
- **THEN** the window offers another attempt, and that attempt delivers the whole text at the place where the user was when they spoke

### Requirement: No Words Lost At The Start
A recording SHALL begin with the first sound the microphone delivers, whether or not the service is connected yet. The window SHALL show that it listens only once the microphone delivers sound.

#### Scenario: Slow connection
- **WHEN** the connection needs two seconds and the user speaks at once
- **THEN** the final text begins with the first word

### Requirement: An Open Microphone Is Visible
The microphone SHALL be open only during a recording. For exactly that time the window SHALL show it, wherever the target is, and offer to end the recording.

#### Scenario: Target out of sight
- **WHEN** the user taps the key in a chat and switches to another screen while recording
- **THEN** the window still shows the open microphone and a way to end the recording

### Requirement: Microphone Access
The application SHALL ask the operating system for the microphone at the first recording. If access is refused or no microphone exists, it SHALL record nothing and say where the system allows it. The user SHALL be able to choose a microphone. If the chosen one is missing, the system's default SHALL be used with a notice. A recording SHALL NOT go on with another microphone than the one it began with.

#### Scenario: Access refused
- **WHEN** the system refuses the microphone
- **THEN** the window names the system setting that allows it and stays usable

#### Scenario: Microphone unplugged
- **WHEN** the microphone disappears during a recording
- **THEN** the recording ends with the sound received so far and its text is inserted

### Requirement: Voice Settings File
Languages, microphone and the setting for hints SHALL be stored in `voice.json` in the configuration directory of the computer the application runs on, and a change SHALL apply to every window. The file SHALL NOT hold the key. A missing or unreadable file SHALL leave the defaults, and an unreadable one SHALL be reported and left as it is until the user changes a setting.

#### Scenario: Unreadable file
- **WHEN** `voice.json` holds invalid JSON
- **THEN** dictation works with the defaults and the settings page names the problem
