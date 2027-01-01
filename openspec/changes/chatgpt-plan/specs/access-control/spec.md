# Spec delta: access-control

## ADDED Requirements

### Requirement: Signing In With ChatGPT
The user SHALL sign in on the pages of OpenAI in their own browser, and SHALL allow the use of their plan there. Splitty SHALL wait for the answer on a port of `127.0.0.1` that is open only meanwhile, and for ten minutes at most. It SHALL take only an answer to its own request, and only an identity that OpenAI has signed for that request. An answer without the right to the plan SHALL sign nobody in. Whoever has signed in here before SHALL NOT become somebody else by signing in again.

#### Scenario: Somebody else finds the port
- **WHEN** a request without the secret of this sign-in reaches the port
- **THEN** it is refused, nothing is exchanged, and the sign-in goes on

#### Scenario: An identity for something else
- **WHEN** the identity was signed for another request, for another application or by nobody, or has expired
- **THEN** nobody is signed in

#### Scenario: The user does not allow it
- **WHEN** they sign in and leave out the use of their plan, or decline
- **THEN** nobody is signed in, and they are told why

### Requirement: The Sign-In Stays On This Computer
What lasts of a sign-in SHALL be in the credential store of the system and nowhere else: in no file, log, message, argument or environment of a program. Without such a store it SHALL last until the application ends, and the user SHALL be told. It SHALL go only to OpenAI, and SHALL be used only for the assistant of that user. No agent, program, page or host can use it or see it.

#### Scenario: Two applications renew it
- **WHEN** another Splitty of the same user has renewed the sign-in meanwhile
- **THEN** this one goes on with the newer one, and the user stays signed in

#### Scenario: The network is away
- **WHEN** the sign-in cannot be renewed because OpenAI is not reached
- **THEN** the user stays signed in

#### Scenario: They have taken the right back
- **WHEN** the user has disconnected Splitty at OpenAI
- **THEN** it signs them out here and says so, and asks with the old sign-in no more

### Requirement: Signing Out
Signing out SHALL end a conversation that the plan pays for, end the sign-in at OpenAI, and remove from this computer all that is good for a request. Where OpenAI is not reached, the user SHALL be told that and how they can end it there.

#### Scenario: The user signs out during a conversation
- **WHEN** they sign out while the assistant works on their plan
- **THEN** nothing more is asked of the model with it
