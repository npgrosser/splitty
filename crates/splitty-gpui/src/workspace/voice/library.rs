//! The saved templates and the skills, as the assistant knows them. It has to
//! know what each template runs, since that is looked at before one is opened.
use super::acts::{failed, CameTo, Done, GONE};
use super::look::Watched;
use super::*;
use crate::workspace::templates::names_with_commands;
use futures::channel::oneshot;
use splitty_client_core::assistant::{Target, Template, View};
use splitty_client_core::templates::{
    Skill, Skills, SkillsRequest, TemplateApiOutcome, TemplateApiRequest, TemplateApiResult,
    TemplateDraft,
};
use splitty_client_core::workspace::{TemplateApplyChoice, TemplateApplyTarget};

/// So many of them are read.
const MOST: usize = 30;
const LATE: &str = "The service does not answer.";
/// Longer nobody waits for the service.
const ANSWERS: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Library {
    saved: Vec<(String, Arc<TemplateDraft>)>,
    /// None until the service has answered once.
    skills: Option<Result<Arc<Skills>, SharedString>>,
    /// The service takes no second request before it has answered the first.
    turn: Arc<futures::lock::Mutex<()>>,
    /// Who waits for an answer, by its request.
    asked: HashMap<Uuid, oneshot::Sender<TemplateApiOutcome>>,
    _reads: Option<Task<()>>,
}

impl Library {
    pub(super) fn templates(&self) -> Vec<Template> {
        let saved = self.saved.iter();
        let saved = saved.map(|(name, draft)| Template {
            name: hosts::display(name),
            commands: commands_of(draft),
        });
        saved.collect()
    }

    pub(super) fn known_skills(&self) -> Vec<(String, String)> {
        let skills = self.skills.iter().flatten().flat_map(|all| &all.skills);
        let about = |skill: &Skill| (skill.name.clone(), skill.description.clone());
        skills.map(about).collect()
    }

    /// Where they are on this computer, in each way to write that. Nothing until
    /// the service has said so.
    pub(super) fn skills_folders(&self) -> Vec<String> {
        let known = self.skills.iter().flatten();
        let folders = known.flat_map(|all| std::iter::once(&all.folder).chain(&all.real));
        folders.filter(|it| !it.is_empty()).cloned().collect()
    }

    pub(super) fn skills(&self) -> Option<&Result<Arc<Skills>, SharedString>> {
        self.skills.as_ref()
    }

    /// The one of this name in that list.
    pub(super) fn template(&self, name: &str) -> Option<Arc<TemplateDraft>> {
        let mut saved = self.saved.iter();
        let (_, draft) = saved.find(|(saved, _)| hosts::display(saved) == name)?;
        Some(draft.clone())
    }
}

/// What a template runs.
fn commands_of(draft: &TemplateDraft) -> Vec<String> {
    let panes = &draft.template().panes;
    let names = names_with_commands(draft).into_iter();
    let commands = names.filter_map(|name| panes.get(&name));
    commands.map(|pane| pane.command.clone()).collect()
}

fn told(outcome: TemplateApiOutcome) -> SharedString {
    match outcome {
        TemplateApiOutcome::Rejected { reason } | TemplateApiOutcome::Uncertain { reason } => {
            reason.into()
        }
        TemplateApiOutcome::OverwriteRequired { .. } => {
            "There is a template of this name already.".into()
        }
        _ => "The service has given another answer.".into(),
    }
}

/// The answer to a request, once it is there.
async fn answer(
    waits: Result<oneshot::Receiver<TemplateApiOutcome>, String>,
    cx: &AsyncApp,
) -> Result<TemplateApiOutcome, SharedString> {
    let late = cx.background_executor().timer(ANSWERS);
    match futures::future::select(waits?, late).await {
        futures::future::Either::Left((Ok(outcome), _)) => Ok(outcome),
        _ => Err(LATE.into()),
    }
}

/// Ask the library of this computer once nobody else does.
async fn ask(
    this: &WeakEntity<Workspace>,
    request: TemplateApiRequest,
    cx: &mut AsyncApp,
) -> Result<TemplateApiOutcome, SharedString> {
    let turn = this.read_with(cx, |this, _| this.voice.library.turn.clone());
    let turn = turn.map_err(|_| GONE)?;
    let _turn = turn.lock().await;
    let asked = this.update(cx, |this, _| this.asks_own_library(request));
    answer(asked.map_err(|_| GONE)?, cx).await
}

impl Workspace {
    /// Take the answer to a request of the assistant. The dialog has the
    /// others.
    pub(in crate::workspace) fn assistant_takes_template(
        &mut self,
        result: TemplateApiResult,
    ) -> Option<TemplateApiResult> {
        match self.voice.library.asked.remove(&result.request_id) {
            Some(waits) => {
                let _ = waits.send(result.outcome);
                None
            }
            None => Some(result),
        }
    }

    fn asks_library(
        &mut self,
        source: SourceToken,
        command: impl FnOnce(Uuid) -> Command,
    ) -> Result<oneshot::Receiver<TemplateApiOutcome>, String> {
        let request = Uuid::new_v4();
        let command = WorkerCommand::new(source, command(request));
        self.commands.try_send(command).map_err(failed)?;
        let (sender, receiver) = oneshot::channel();
        // Nobody waits for these any more.
        self.voice
            .library
            .asked
            .retain(|_, waits| !waits.is_canceled());
        self.voice.library.asked.insert(request, sender);
        Ok(receiver)
    }

    fn asks_own_library(
        &mut self,
        request: TemplateApiRequest,
    ) -> Result<oneshot::Receiver<TemplateApiOutcome>, String> {
        let owner = self.library_owner().ok_or("There is no workspace yet")?;
        self.asks_library(owner, |request_id| Command::TemplateApi {
            connection: owner.connection_id(),
            request_id,
            request,
        })
    }

    /// The library is on this computer, also for the Screens of hosts.
    fn library_owner(&self) -> Option<SourceToken> {
        self.local_model().map(SourceWorkspace::source_token)
    }

    /// Read the library while the assistant is open.
    pub(in crate::workspace) fn read_library(&mut self, cx: &mut Context<Self>) {
        if self.voice.mode.is_none() {
            return;
        }
        self.voice.library._reads = Some(cx.spawn(async move |this, cx| {
            if let Ok(TemplateApiOutcome::Catalog(catalog)) =
                ask(&this, TemplateApiRequest::List, cx).await
            {
                let mut saved = Vec::new();
                for entry in catalog.entries().iter().take(MOST) {
                    let slug = entry.slug.clone();
                    let load = TemplateApiRequest::Load { slug };
                    if let Ok(TemplateApiOutcome::Draft(draft)) = ask(&this, load, cx).await {
                        saved.push((entry.display_name.clone(), draft));
                    }
                }
                let _ = this.update(cx, |this, _| this.voice.library.saved = saved);
            }
            if let Ok(reads) = this.update(cx, |this, cx| this.read_skills(cx)) {
                reads.await;
            }
        }));
    }

    /// Ask for the skills, or change them first.
    fn asks_for_skills(
        &mut self,
        request: SkillsRequest,
        cx: &mut Context<Self>,
    ) -> Task<Result<Arc<Skills>, SharedString>> {
        cx.spawn(async move |this, cx| {
            let skills = match ask(&this, TemplateApiRequest::Skills(request), cx).await? {
                TemplateApiOutcome::Skills(skills) => skills,
                other => return Err(told(other)),
            };
            let _ = this.update(cx, |this, cx| {
                this.voice.library.skills = Some(Ok(skills.clone()));
                cx.notify();
            });
            Ok(skills)
        })
    }

    /// The user may have changed them since.
    pub(super) fn read_skills(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let reads = self.asks_for_skills(SkillsRequest::Read, cx);
        cx.spawn(async move |this, cx| {
            if let Err(problem) = reads.await {
                let _ = this.update(cx, |this, cx| {
                    this.voice.library.skills = Some(Err(problem));
                    cx.notify();
                });
            }
        })
    }

    /// What a skill says by now.
    pub(super) fn read_skill(&mut self, name: &str, cx: &mut Context<Self>) -> Done {
        let (name, reads) = (
            name.to_owned(),
            self.asks_for_skills(SkillsRequest::Read, cx),
        );
        Done::Later(cx.spawn(async move |_, _| {
            let skills = reads.await?;
            let skill = skills.skills.iter().find(|skill| skill.name == name);
            let skill = skill.ok_or("This skill is gone")?;
            let text = format!("The user has written this down:\n{}", skill.text);
            Ok((text.into(), CameTo::Open))
        }))
    }

    pub(super) fn save_skill(
        &mut self,
        skill: &Skill,
        replaces: bool,
        cx: &mut Context<Self>,
    ) -> Done {
        let save = SkillsRequest::Save {
            skill: skill.clone(),
            replace: replaces,
        };
        let saves = self.asks_for_skills(save, cx);
        Done::Later(cx.spawn(async move |_, _| match saves.await {
            Ok(_) => Ok(("It is written down.".into(), CameTo::Success)),
            Err(late) if late == LATE => {
                Err("The service does not answer. It may still write the skill down.".into())
            }
            Err(problem) => Err(problem),
        }))
    }

    /// Show the folder with the skills beside a terminal of this computer, with
    /// an example in it the first time.
    pub(super) fn show_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prepared = self.asks_for_skills(SkillsRequest::Prepare, cx);
        cx.spawn_in(window, async move |this, cx| {
            let skills = prepared.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = skills.map_err(|error| error.to_string());
                let shown = shown.and_then(|skills| this.show_folder(&skills.folder, window, cx));
                if let Err(problem) = shown {
                    this.voice_notice(problem, cx);
                }
            });
        })
        .detach();
    }

    fn show_folder(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let scene = self.voice_scene(cx);
        let here = scene.screens.iter().filter(|screen| screen.host.is_none());
        let panes: Vec<_> = here.flat_map(|screen| &screen.panes).collect();
        let is_terminal = |key: &PaneKey| {
            let model = self.model_for_source(key.source_id());
            model.is_some_and(|model| model.terminal_token(key.pane_id()).is_some())
        };
        let mut panes = panes.into_iter().filter(|pane| is_terminal(&pane.key));
        let focused = scene.focused().filter(|pane| is_terminal(&pane.key));
        let focused = focused.filter(|pane| panes.clone().any(|other| other.key == pane.key));
        let pane = focused.or_else(|| panes.next()).ok_or_else(|| {
            format!("Open a terminal on this computer first. The skills are in {folder}")
        })?;
        let pane = pane.key.clone();
        self.show_screens(window, cx);
        self.bring_into_view(&Target::Pane(pane.clone()), window, cx)?;
        if let Done::Later(opens) = self.view_beside(&pane, &View::File(folder.into()), cx)? {
            opens.detach();
        }
        Ok(())
    }

    /// Save the layout of a Screen. Its own service reads it, and the one of
    /// this computer keeps it.
    pub(super) fn save_as_template(
        &mut self,
        screen: &ScreenKey,
        name: &str,
        replaces: bool,
        cx: &mut Context<Self>,
    ) -> Result<Done, String> {
        let source = self.model_for_source(screen.source_id()).ok_or(GONE)?;
        let source = source.source_token();
        let owner = self.library_owner().ok_or("There is no workspace yet")?;
        let (screen, name) = (screen.screen_id().to_owned(), name.to_owned());
        let extract = |request_id| Command::ExtractTemplate {
            owner: owner.connection_id(),
            request_id,
            screen,
            name: name.clone(),
            root: String::new(),
        };
        let draft = self.asks_library(source, extract);
        Ok(Done::Later(cx.spawn(async move |this, cx| {
            let draft = match answer(draft, cx).await? {
                TemplateApiOutcome::Draft(draft) => draft,
                other => return Err(told(other)),
            };
            let save = TemplateApiRequest::Save {
                included_commands: names_with_commands(&draft),
                draft,
                name,
                overwrite_confirmed: replaces,
            };
            match ask(&this, save, cx).await? {
                TemplateApiOutcome::Saved { .. } => {}
                other => return Err(told(other)),
            }
            let _ = this.update(cx, |this, cx| this.read_library(cx));
            Ok(("It is in the library.".into(), CameTo::Success))
        })))
    }

    /// Open a layout with its programs as a new Screen, in one step.
    pub(super) fn open_layout(
        &mut self,
        draft: Arc<TemplateDraft>,
        host: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<Watched>, String> {
        let host = host.map(|host| self.known_host(host).ok_or("This host is gone"));
        let host = host.transpose()?;
        let model = self.model.as_ref().ok_or("There is no workspace yet")?;
        let source = match &host {
            None => model.local_source().source_id(),
            Some(host) => host.source.ok_or("This host is not connected")?.0,
        };
        let source = model
            .source(source)
            .filter(|source| model.execution_token(source.source_id()).is_some())
            .ok_or("This host is not connected")?;
        let new = TemplateApplyTarget::NewScreen;
        let plan = source.prepare_template_apply(Uuid::new_v4(), draft, new, String::new());
        let plan = Arc::new(plan.map_err(failed)?);
        let panes = plan.projection().pane_ids().map(|id| {
            let key = source.pane_key(id.as_str());
            let name = plan.pane_name(id.as_str());
            let pane = name.and_then(|name| plan.draft().template().panes.get(name));
            match pane {
                Some(pane) => Watched::opened(key, &pane.dir, &pane.command),
                None => Watched::opened(key, "", ""),
            }
        });
        let panes: Vec<_> = panes.collect();
        let apply = Command::ApplyTemplate {
            plan: plan.clone(),
            choice: TemplateApplyChoice::RunCommands,
            replace_confirmed: false,
        };
        self.commands
            .try_send(WorkerCommand::new(plan.source_token(), apply))
            .map_err(failed)?;
        // The panel of its host has done its part. The host stays connected
        // for the Screen.
        self.close_drawer_popover(window, cx);
        if self.destination != Destination::Screens {
            self.show_screens(window, cx);
        }
        self.cancel_remote_create_follow();
        self.pending_template_apply = Some((plan.connection_id(), plan.request_id()));
        self.voice.applies = Some(plan.request_id());
        // The user is where they wanted to be.
        self.voice.back = None;
        self.sync_visible(cx);
        cx.notify();
        Ok(panes)
    }
}
