## MODIFIED Requirements

### Requirement: Starting The Desktop App Again
A window whose service has ended or could not be started SHALL offer to start the application again. That SHALL be an ordinary launch with the options of the running application, and with `--reconnect-host TARGET` for each host that had Screens in one of its windows when the service ended, or that was lost before (see `remote-screens`, Hosts Of A Lost Application) and has had none in a window since. Where these name no WSL target, the new one chooses it as at any launch. The running application SHALL end only once the new one has been started, and SHALL start one for all of its windows.

#### Scenario: Start again
- **WHEN** the user takes the offer
- **THEN** another application starts, the hosts that were open are connected again (see remote-screens, Hosts Of A Lost Application), other remembered hosts return as after any launch, and so do the Screens of a service that is still there (see screen-handoff), and the old application ends with all of its windows, also when the one that was asked has closed meanwhile

#### Scenario: A desktop that was resumed by its identity
- **WHEN** an application that was started with `--resume-desktop` is started again this way
- **THEN** the new one does not ask for that identity, whose service may be gone, and resumes what an ordinary launch finds

#### Scenario: The application cannot be started
- **WHEN** the new application cannot be started
- **THEN** the old one stays open with what it shows, says why, and offers it once more

#### Scenario: A start that failed
- **WHEN** the local service cannot be started, for example because WSL is missing
- **THEN** the window offers the same beside the reason

#### Scenario: Started again before its hosts are back
- **WHEN** an application that was started with `--reconnect-host vm1` has to start again before the Screens of `vm1` are back, for example because it got no service or `vm1` did not answer
- **THEN** the new one is started with `--reconnect-host vm1` as well

#### Scenario: Started again after a host was closed
- **WHEN** an application that was started with `--reconnect-host vm1` has connected `vm1`, the user has closed that host, and the service ends
- **THEN** the new one is started without it
