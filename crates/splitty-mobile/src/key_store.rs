//! Android's key store, called through JNI. The calls need only classes of the
//! system itself, which every attached thread finds.
use crate::{
    activity::{Activity, JavaError, NO_SCREEN_LOCK},
    device_key::{KeyState, KeyStore},
};
use anyhow::Context as _;
use jni::{
    jni_sig, jni_str,
    objects::{JByteArray, JObject, JString, JValue},
    Env,
};

const PROVIDER: &str = "AndroidKeyStore";
const ALIAS: &str = "splitty-device-key-2";
/// The key of earlier previews, which signed without the user.
const FORMER_ALIAS: &str = "splitty-device-key";
/// `KeyProperties.PURPOSE_SIGN`.
const PURPOSE_SIGN: i32 = 4;
/// `KeyProperties.AUTH_BIOMETRIC_STRONG | KeyProperties.AUTH_DEVICE_CREDENTIAL`.
const AUTHENTICATORS: i32 = 2 | 1;
/// How long the key signs after the user confirmed who they are, in the app or
/// by unlocking the device. Long enough that a change of the network does not
/// ask each time; `lock::AWAY` is what closes the app itself. It is part of the
/// key and cannot be changed later.
const VALID_SECONDS: i32 = 15 * 60;

pub struct AndroidKeyStore(Activity);

impl AndroidKeyStore {
    pub fn new(activity: Activity) -> Self {
        let keys = Self(activity);
        let forgotten = keys.with(|env| {
            let store = open(env)?;
            let alias = env.new_string(FORMER_ALIAS)?;
            env.call_method(
                &store,
                jni_str!("deleteEntry"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&alias)],
            )?
            .v()
        });
        if let Err(error) = forgotten {
            log::warn!("the key of an earlier preview was not deleted: {error:#}");
        }
        keys
    }

    fn with<T>(
        &self,
        work: impl FnOnce(&mut Env<'_>) -> jni::errors::Result<T>,
    ) -> anyhow::Result<T> {
        self.0.with(|env, _| work(env))
    }
}

impl KeyStore for AndroidKeyStore {
    fn public(&self) -> anyhow::Result<Option<Vec<u8>>> {
        self.with(|env| {
            let store = open(env)?;
            let alias = env.new_string(ALIAS)?;
            let certificate = env
                .call_method(
                    &store,
                    jni_str!("getCertificate"),
                    jni_sig!("(Ljava/lang/String;)Ljava/security/cert/Certificate;"),
                    &[JValue::Object(&alias)],
                )?
                .l()?;
            if certificate.is_null() {
                return Ok(None);
            }
            let public = env
                .call_method(
                    &certificate,
                    jni_str!("getPublicKey"),
                    jni_sig!("()Ljava/security/PublicKey;"),
                    &[],
                )?
                .l()?;
            encoded(env, &public).map(Some)
        })
        .context("reading the key")
    }

    fn create(&self) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(self.0.has_screen_lock()?, NO_SCREEN_LOCK);
        self.with(|env| {
            let parameters = parameters(env)?;
            let (algorithm, provider) = (env.new_string("EC")?, env.new_string(PROVIDER)?);
            let generator = env
                .call_static_method(
                    jni_str!("java/security/KeyPairGenerator"),
                    jni_str!("getInstance"),
                    jni_sig!(
                        "(Ljava/lang/String;Ljava/lang/String;)Ljava/security/KeyPairGenerator;"
                    ),
                    &[JValue::Object(&algorithm), JValue::Object(&provider)],
                )?
                .l()?;
            env.call_method(
                &generator,
                jni_str!("initialize"),
                jni_sig!("(Ljava/security/spec/AlgorithmParameterSpec;)V"),
                &[JValue::Object(&parameters)],
            )?
            .v()?;
            let pair = env
                .call_method(
                    &generator,
                    jni_str!("generateKeyPair"),
                    jni_sig!("()Ljava/security/KeyPair;"),
                    &[],
                )?
                .l()?;
            let public = env
                .call_method(
                    &pair,
                    jni_str!("getPublic"),
                    jni_sig!("()Ljava/security/PublicKey;"),
                    &[],
                )?
                .l()?;
            encoded(env, &public)
        })
        .context("creating the key")
    }

    fn state(&self) -> anyhow::Result<KeyState> {
        let Err(error) = self.with(|env| signature(env).map(drop)) else {
            return Ok(KeyState::Ready);
        };
        let exception = error.downcast_ref::<JavaError>();
        match exception.and_then(|error| error.name.rsplit('.').next()) {
            Some("UserNotAuthenticatedException") => Ok(KeyState::NeedsUser),
            Some("KeyPermanentlyInvalidatedException") => Ok(KeyState::Gone),
            _ => Err(error.context("asking for the key")),
        }
    }

    fn sign(&self, data: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.with(|env| {
            let signature = signature(env)?;
            let data = env.byte_array_from_slice(data)?;
            env.call_method(
                &signature,
                jni_str!("update"),
                jni_sig!("([B)V"),
                &[JValue::Object(&data)],
            )?
            .v()?;
            let signed = env
                .call_method(&signature, jni_str!("sign"), jni_sig!("()[B"), &[])?
                .l()?;
            byte_vec(env, signed)
        })
        .context("signing with the key")
    }
}

/// The key store, with the keys of this app.
fn open<'a>(env: &mut Env<'a>) -> jni::errors::Result<JObject<'a>> {
    let provider = env.new_string(PROVIDER)?;
    let store = env
        .call_static_method(
            jni_str!("java/security/KeyStore"),
            jni_str!("getInstance"),
            jni_sig!("(Ljava/lang/String;)Ljava/security/KeyStore;"),
            &[JValue::Object(&provider)],
        )?
        .l()?;
    env.call_method(
        &store,
        jni_str!("load"),
        jni_sig!("(Ljava/security/KeyStore$LoadStoreParameter;)V"),
        &[JValue::Object(&JObject::null())],
    )?
    .v()?;
    Ok(store)
}

/// A signature that the key has started, which it refuses without the user.
fn signature<'a>(env: &mut Env<'a>) -> jni::errors::Result<JObject<'a>> {
    let store = open(env)?;
    let alias = env.new_string(ALIAS)?;
    // A handle to the key. It has no private half to give away.
    let key = env
        .call_method(
            &store,
            jni_str!("getKey"),
            jni_sig!("(Ljava/lang/String;[C)Ljava/security/Key;"),
            &[JValue::Object(&alias), JValue::Object(&JObject::null())],
        )?
        .l()?;
    let algorithm = env.new_string("SHA256withECDSA")?;
    let signature = env
        .call_static_method(
            jni_str!("java/security/Signature"),
            jni_str!("getInstance"),
            jni_sig!("(Ljava/lang/String;)Ljava/security/Signature;"),
            &[JValue::Object(&algorithm)],
        )?
        .l()?;
    env.call_method(
        &signature,
        jni_str!("initSign"),
        jni_sig!("(Ljava/security/PrivateKey;)V"),
        &[JValue::Object(&key)],
    )?
    .v()?;
    Ok(signature)
}

/// A P-256 key that signs SHA-256 digests and does nothing else, for a while
/// after the user confirmed who they are.
fn parameters<'a>(env: &mut Env<'a>) -> jni::errors::Result<JObject<'a>> {
    let builder_class = jni_str!("android/security/keystore/KeyGenParameterSpec$Builder");
    let alias = env.new_string(ALIAS)?;
    let builder = env.new_object(
        builder_class,
        jni_sig!("(Ljava/lang/String;I)V"),
        &[JValue::Object(&alias), JValue::Int(PURPOSE_SIGN)],
    )?;
    let curve = env.new_string("secp256r1")?;
    let curve = env.new_object(
        jni_str!("java/security/spec/ECGenParameterSpec"),
        jni_sig!("(Ljava/lang/String;)V"),
        &[JValue::Object(&curve)],
    )?;
    env.call_method(
        &builder,
        jni_str!("setAlgorithmParameterSpec"),
        jni_sig!(
            "(Ljava/security/spec/AlgorithmParameterSpec;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"
        ),
        &[JValue::Object(&curve)],
    )?;
    let digest = env.new_string("SHA-256")?;
    let digests = env.new_object_type_array::<JString>(1, &digest)?;
    env.call_method(
        &builder,
        jni_str!("setDigests"),
        jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
        &[JValue::Object(&digests)],
    )?;
    env.call_method(
        &builder,
        jni_str!("setUserAuthenticationRequired"),
        jni_sig!("(Z)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
        &[JValue::Bool(true)],
    )?;
    if android_activity::AndroidApp::sdk_version() >= 30 {
        env.call_method(
            &builder,
            jni_str!("setUserAuthenticationParameters"),
            jni_sig!("(II)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
            &[JValue::Int(VALID_SECONDS), JValue::Int(AUTHENTICATORS)],
        )?;
    } else {
        env.call_method(
            &builder,
            jni_str!("setUserAuthenticationValidityDurationSeconds"),
            jni_sig!("(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;"),
            &[JValue::Int(VALID_SECONDS)],
        )?;
    }
    env.call_method(
        &builder,
        jni_str!("build"),
        jni_sig!("()Landroid/security/keystore/KeyGenParameterSpec;"),
        &[],
    )?
    .l()
}

/// `Key.getEncoded` of a public key: its `SubjectPublicKeyInfo`.
fn encoded(env: &mut Env<'_>, key: &JObject<'_>) -> jni::errors::Result<Vec<u8>> {
    let encoded = env
        .call_method(key, jni_str!("getEncoded"), jni_sig!("()[B"), &[])?
        .l()?;
    byte_vec(env, encoded)
}

fn byte_vec(env: &mut Env<'_>, array: JObject<'_>) -> jni::errors::Result<Vec<u8>> {
    let array = env.cast_local::<JByteArray>(array)?;
    env.convert_byte_array(array)
}
