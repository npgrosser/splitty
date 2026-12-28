//! The app's activity (`packaging/android/java/dev/splitty/SplittyActivity.java`)
//! through JNI, with the system's question for the user of the device.
use crate::{
    forwards::{Notice, Text},
    lock::{Answer, Asker, Refusal},
};
use android_activity::AndroidApp;
use jni::{
    errors::ThrowRuntimeExAndDefault,
    jni_sig, jni_str,
    objects::{JClass, JObject, JString, JValue},
    Env, EnvUnowned, JavaVM, NativeMethod,
};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicI64, Ordering},
        LazyLock, Mutex,
    },
};
use tokio::sync::watch;

/// The number of the open question and who waits for its answer. An activity
/// that ends can still answer its question after the next one asked another.
static WAITING: Mutex<Option<(i64, Waiting)>> = Mutex::new(None);
static QUESTIONS: AtomicI64 = AtomicI64::new(0);

/// Changes when the user stops the forwards from their notification.
static STOPPED: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::channel(()).0);

type Waiting = Box<dyn FnOnce(Answer) + Send>;

/// A Java exception, taken from the thread it was pending on.
#[derive(Debug)]
pub struct JavaError {
    pub name: String,
    message: String,
}

impl std::fmt::Display for JavaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name, self.message)
    }
}

impl std::error::Error for JavaError {}

#[derive(Clone)]
pub struct Activity(AndroidApp);

impl Activity {
    /// Takes the answers of the activity from here on.
    pub fn new(app: AndroidApp) -> anyhow::Result<Self> {
        let activity = Self(app);
        activity.with(|env, activity| {
            let class = env.get_object_class(activity)?;
            // SAFETY: `answered` has the parameters of the static native method
            // it is registered under, a `long`, an `int` and a `String`, and returns
            // nothing. `stop_forwards` has none and returns nothing either.
            unsafe {
                let method = NativeMethod::from_raw_parts(
                    jni_str!("nativeAnswered"),
                    jni_str!("(JILjava/lang/String;)V"),
                    answered as *const () as *mut c_void,
                );
                let stop = NativeMethod::from_raw_parts(
                    jni_str!("nativeStopForwards"),
                    jni_str!("()V"),
                    stop_forwards as *const () as *mut c_void,
                );
                env.register_native_methods(&class, &[method, stop])
            }
        })?;
        Ok(activity)
    }

    /// Runs `work` on this thread with the activity. A Java exception becomes a
    /// [`JavaError`] and is not left pending.
    pub fn with<T>(
        &self,
        work: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
    ) -> anyhow::Result<T> {
        // SAFETY: the pointer is the process's JavaVM, which lives as long as
        // the process.
        let vm = unsafe { JavaVM::from_raw(self.0.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| {
            // SAFETY: the activity's global reference is valid while `self.0`
            // lives, and `JObject` does not delete it.
            let activity = unsafe { JObject::from_raw(env, self.0.activity_as_ptr().cast()) };
            work(env, &activity).map_err(|error| match env.exception_catch() {
                Err(jni::errors::Error::CaughtJavaException { name, msg, .. }) => {
                    let message = msg;
                    JavaError { name, message }.into()
                }
                _ => error.into(),
            })
        })
    }

    /// Whether the device has a PIN, pattern or password.
    pub fn has_screen_lock(&self) -> anyhow::Result<bool> {
        self.with(|env, activity| {
            env.call_method(activity, jni_str!("hasScreenLock"), jni_sig!("()Z"), &[])?
                .z()
        })
    }

    fn try_to_ask(&self, question: i64) -> anyhow::Result<()> {
        anyhow::ensure!(self.has_screen_lock()?, NO_SCREEN_LOCK);
        self.with(|env, activity| {
            env.call_method(
                activity,
                jni_str!("askUser"),
                jni_sig!("(J)V"),
                &[JValue::Long(question)],
            )?
            .v()
        })
    }
}

pub const NO_SCREEN_LOCK: &str = "Set up a screen lock (PIN, pattern or password) in the \
     device's settings first. Splitty needs it to protect the access to your hosts.";

impl Asker for Activity {
    fn ask(&self, answered: Box<dyn FnOnce(Answer) + Send>) {
        let question = QUESTIONS.fetch_add(1, Ordering::Relaxed);
        // Whoever waited for a former question gets no answer any more.
        let former = WAITING
            .lock()
            .expect("question")
            .replace((question, answered));
        drop(former);
        if let Err(error) = self.try_to_ask(question) {
            answer(question, Err(Refusal::Failed(format!("{error:#}"))));
        }
    }
}

impl Notice for Activity {
    fn show(&self, text: Option<&Text>) {
        let shown = self.with(|env, activity| {
            let (title, lines) = match text {
                Some(text) => (
                    JObject::from(env.new_string(&text.title)?),
                    JObject::from(env.new_string(&text.lines)?),
                ),
                None => (JObject::null(), JObject::null()),
            };
            env.call_method(
                activity,
                jni_str!("showForwards"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                &[JValue::Object(&title), JValue::Object(&lines)],
            )?
            .v()
        });
        if let Err(error) = shown {
            log::warn!("the forwards have no notification: {error:#}");
        }
    }

    fn stopped(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
        let mut stopped = STOPPED.subscribe();
        Box::pin(async move {
            // The sender lives as long as the process.
            let _ = stopped.changed().await;
        })
    }
}

/// `SplittyActivity.nativeStopForwards`, on the Java UI thread.
extern "system" fn stop_forwards<'local>(_env: EnvUnowned<'local>, _activity: JClass<'local>) {
    STOPPED.send_replace(());
}

fn answer(question: i64, answer: Answer) {
    let waiting = (WAITING.lock().expect("question")).take_if(|(open, _)| *open == question);
    if let Some((_, waiting)) = waiting {
        waiting(answer);
    }
}

/// `SplittyActivity.nativeAnswered`, on the Java UI thread.
extern "system" fn answered<'local>(
    mut env: EnvUnowned<'local>,
    _activity: JClass<'local>,
    question: i64,
    outcome: i32,
    reason: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let given = match outcome {
            0 => Ok(()),
            1 => Err(Refusal::Declined),
            2 => Err(Refusal::Interrupted),
            _ => Err(Refusal::Failed(if reason.is_null() {
                "The system could not ask who you are.".into()
            } else {
                String::from(reason.mutf8_chars(env)?)
            })),
        };
        answer(question, given);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}
