# Tasks

- [x] 1.1 Try a refused open again for a bounded time, and give the refusals their own messages (`admission.rs`, unit).
- [x] 1.2 Use it for the owned helper on both sides and for the embedded service (`daemon_lifecycle.rs`, extends an existing smoke test because the slots of both processes count; `embedded.rs`, `ssh_prompts.rs`, in-process).
- [x] 1.3 Several real starts in a row without a refused open. 72 starts with a fresh configuration on a busy machine: all showed the chosen theme, before it was missing in 8 of 93.
- [x] 1.4 Independent review by another model family, three rounds. Probe: all opening slots taken, one embedded open on each of 16 connectors, then the slots are released. Expected: the opens go on. Observed: they held each other until their time ran out. Ten findings about opens. Nine are fixed, and the order of the opens is no longer promised. The last round passed.
