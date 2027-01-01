# Spec delta: access-control

## ADDED Requirements

### Requirement: Signing In With ChatGPT
The user SHALL sign in on the pages of OpenAI in their own browser, and SHALL allow the use of their plan there. Splitty SHALL wait for the answer on a port of `127.0.0.1` that is open only meanwhile, and for ten minutes at most. It SHALL take only an answer to its own request from the browser that it has opened, and only an identity that OpenAI has signed for that request. What the browser is started with SHALL contain neither a secret of the sign-in nor the account. An answer without the right to the plan SHALL sign nobody in. Whoever has signed in here before SHALL become somebody else only by saying so.

#### Scenario: Somebody else finds the port
- **WHEN** requests without the secret of this sign-in, from another browser, or connections that say nothing reach the port
- **THEN** they are refused, nothing is exchanged, and the sign-in goes on without waiting for them

#### Scenario: An identity for something else
- **WHEN** the identity was signed for another request, for another application or by nobody, or has expired
- **THEN** nobody is signed in

#### Scenario: The user does not allow it
- **WHEN** they sign in and leave out the use of their plan, or decline
- **THEN** nobody is signed in, and they are told why

### Requirement: The Sign-In Stays On This Computer
What lasts of a sign-in SHALL be in the credential store of the system and nowhere else: in no file, log, message, argument or environment of a program. Without such a store it SHALL last until the application ends, and the user SHALL be told. It SHALL go only to OpenAI, and SHALL be used only for the assistant of that user. No agent, program, page or host can use it or see it.

#### Scenario: Two applications renew it
- **WHEN** two Splittys of the same user need a new token at the same time
- **THEN** one waits for the other and goes on from what that one got, and the user stays signed in

#### Scenario: Signed out in another application
- **WHEN** the user signs out in one Splitty while another one of theirs still works on the plan
- **THEN** the other one ends as well when it needs a new token, and signs nobody in again

#### Scenario: The network is away
- **WHEN** the sign-in cannot be renewed because OpenAI is not reached, or something else answers in its place
- **THEN** the user stays signed in

#### Scenario: They have taken the right back
- **WHEN** the user has disconnected Splitty at OpenAI
- **THEN** it signs them out here and says so, and asks with the old sign-in no more

### Requirement: Signing Out
Signing out SHALL end a conversation that the plan pays for, end the sign-in at OpenAI, and remove from this computer all that is good for a request. Where one of both fails, the user SHALL be told that and how they can end it at OpenAI.

#### Scenario: The user signs out during a conversation
- **WHEN** they sign out while the assistant works on their plan
- **THEN** nothing more is asked of the model with it
