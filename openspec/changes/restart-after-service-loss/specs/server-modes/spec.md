## ADDED Requirements

### Requirement: End Of The Desktop App's Service
When the local service of a running desktop app ends, the app SHALL count every connection as lost, also those to hosts, which lead through that service. Each window SHALL keep the last picture of what it shows, say that the service has ended and why, and pass no input on. What waits for an answer of the service SHALL wait no longer. The app SHALL NOT start another service by itself, nor a helper of its own in WSL, since whoever ended this one may have meant to.

#### Scenario: The service ends under a window
- **WHEN** the service of a running app ends while a window shows a terminal
- **THEN** the window keeps the last picture of that terminal, says that the service has ended with the reason, and offers to start the application again

#### Scenario: A Screen of a host
- **WHEN** the service ends while a window shows the Screen of a connected host
- **THEN** the window says the same there, and the chats of that Screen keep their pages and say that they are offline

#### Scenario: A page of a host
- **WHEN** the service ends while a pane shows a web page that came through a forward
- **THEN** the page ends as with the end of its forward, and nothing more is requested at its local port

#### Scenario: Another Screen
- **WHEN** the user selects another Screen or tab of the window after the end
- **THEN** the window shows the last picture of that one

#### Scenario: Closing
- **WHEN** the user closes a window or quits after the end, or has done so before and the service has not answered yet
- **THEN** it closes without a question

#### Scenario: A window that is behind
- **WHEN** the service ends while a window has not read all of its updates
- **THEN** the window reads them and then hears of the end

#### Scenario: WSL is shut down
- **WHEN** the user shuts down the WSL distribution of the service
- **THEN** the app starts nothing in it until the user asks for it

### Requirement: Starting The Desktop App Again
A window whose service has ended or could not be started SHALL offer to start the application again. That SHALL be an ordinary launch with the options of the running application. Where these name no WSL target, the new one chooses it as at any launch. The running application SHALL end only once the new one has been started, and SHALL start one for all of its windows.

#### Scenario: Start again
- **WHEN** the user takes the offer
- **THEN** another application starts, retained Screens and remembered hosts return as after any launch, and the old application ends with all of its windows, also when the one that was asked has closed meanwhile

#### Scenario: A desktop that was resumed by its identity
- **WHEN** an application that was started with `--resume-desktop` is started again this way
- **THEN** the new one does not ask for that identity, whose service may be gone, and resumes what an ordinary launch finds

#### Scenario: The application cannot be started
- **WHEN** the new application cannot be started
- **THEN** the old one stays open with what it shows, says why, and offers it once more

#### Scenario: A start that failed
- **WHEN** the local service cannot be started, for example because WSL is missing
- **THEN** the window offers the same beside the reason

## MODIFIED Requirements

### Requirement: Windows Startup Progress
The native Windows app started without a WSL target SHALL open its window while it prepares its WSL backend, not after it. Until its workspace is shown, the window SHALL name the current phase as plain text: choosing a distribution, starting it, installing the backend, starting the backend, connecting. A failure before the workspace is shown SHALL stay in the window with its reason and the phase it ended; the app SHALL NOT exit on its own because of it.

#### Scenario: Start while WSL is not running
- **WHEN** the app starts without arguments and the remembered distribution is not running
- **THEN** the window shows that the distribution is being started, then that the backend starts and connects, and then the workspace

#### Scenario: First start of a version
- **WHEN** the distribution lacks the backend of the app's version
- **THEN** the window shows that the backend is being installed in that distribution before it is started

#### Scenario: A phase fails
- **WHEN** the distribution cannot be used or the backend cannot be installed or started
- **THEN** the window shows the reason and the phase that failed, and the app keeps running until the window is closed or the user starts the application again

#### Scenario: Window closed during the preparation
- **WHEN** the window is closed while a `wsl.exe` call of the preparation runs
- **THEN** the app ends that call and exits without starting the backend
