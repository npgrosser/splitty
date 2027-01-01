# Spec delta: assistant

## ADDED Requirements

### Requirement: A Plan Of The User Can Pay
A user who is signed in with ChatGPT and has allowed it SHALL be able to have their plan pay for the model of the assistant, its checks and its searches instead of the account of their API key. Everything else about the assistant SHALL be the same, above all what waits for the user. Signing in SHALL make the plan pay, and with a plan and a key the user SHALL choose. Nothing SHALL change from one to the other by itself. A change SHALL hold from the next request on, once nothing is under way any more.

#### Scenario: A plan and a key
- **WHEN** the user has a key, signs in with ChatGPT and opens the assistant
- **THEN** its model works on their plan, and after they choose the key it works on that from their next request

#### Scenario: The plan is used up
- **WHEN** OpenAI refuses a request because the plan has nothing left for Splitty, and there is a key
- **THEN** the user is told so, and nothing is sent with the key

#### Scenario: The plan has gone
- **WHEN** the plan is to pay, and the sign-in has ended or cannot be read, and there is a key
- **THEN** the assistant asks nothing of the model and leads to its settings, where the user signs in again or chooses the key

### Requirement: Typing Needs No Key
With a plan that pays, the assistant SHALL work without an API key for whoever types. Where it would listen without a key, it SHALL say once that this needs one, and SHALL open without listening from then on.

#### Scenario: A plan and no key
- **WHEN** the assistant opens, would listen, and there is a plan and no key
- **THEN** the microphone closes, the user is told why, and what they type is answered

### Requirement: What A Plan Pays Costs Nothing More
The estimate of costs SHALL count what a plan pays for as nothing, and the settings SHALL lead to the usage at OpenAI.

#### Scenario: Costs with a plan
- **WHEN** costs are added up and a plan pays for a task
- **THEN** the sum does not grow by it
