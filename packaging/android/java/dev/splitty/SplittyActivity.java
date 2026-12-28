package dev.splitty;

import android.Manifest;
import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.hardware.biometrics.BiometricManager.Authenticators;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;

import dev.zed.gpui.GpuiActivity;

/**
 * The app's activity: GPUI's, with the system's question for the user of the device.
 *
 * <p>The question takes a fingerprint or face of the strong class, or the device's PIN,
 * pattern or password. An answer also releases the device's key for a while, which the
 * key store ties to the same means.
 */
public class SplittyActivity extends GpuiActivity {
    // The outcomes, as crates/splitty-mobile/src/activity.rs reads them.
    private static final int CONFIRMED = 0;
    private static final int DECLINED = 1;
    private static final int INTERRUPTED = 2;
    private static final int FAILED = 3;

    private static final int NOTIFICATIONS_REQUEST = 1;

    /** The user was asked in this run whether the app may show notifications. */
    private boolean askedForNotifications;

    private static native void nativeAnswered(long question, int outcome, String reason);

    /** The user stops the forwards from their notification. */
    static native void nativeStopForwards();

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        // The list of recent apps would show the terminals of a locked app.
        if (Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(false);
    }

    /** The native side, and with it every forward, ends with the activity. */
    @Override protected void onDestroy() {
        ForwardService.hide(this);
        super.onDestroy();
    }

    /** Shows what the app forwards and keeps it running, or neither without a title. Any thread. */
    public void showForwards(String title, String text) {
        runOnUiThread(() -> {
            // What the native side said before it ended is over.
            if (isDestroyed()) return;
            if (title == null) {
                ForwardService.hide(this);
                return;
            }
            ForwardService.show(this, title, text);
            if (Build.VERSION.SDK_INT >= 33 && !askedForNotifications
                    && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                            != PackageManager.PERMISSION_GRANTED) {
                askedForNotifications = true;
                requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS},
                        NOTIFICATIONS_REQUEST);
            }
        });
    }

    /** A notification from before the permission does not appear by itself. */
    @Override public void onRequestPermissionsResult(int request, String[] names, int[] results) {
        super.onRequestPermissionsResult(request, names, results);
        if (request == NOTIFICATIONS_REQUEST) ForwardService.showAgain();
    }

    /** Whether the device has a PIN, pattern or password. Any thread. */
    public boolean hasScreenLock() {
        return getSystemService(KeyguardManager.class).isDeviceSecure();
    }

    /** Asks the user; the answer goes to {@link #nativeAnswered}. Any thread. */
    public void askUser(long question) {
        runOnUiThread(() -> {
            try {
                if (Build.VERSION.SDK_INT >= 30) askWithPrompt(question);
                else askWithCredential(question);
            } catch (RuntimeException error) {
                nativeAnswered(question, FAILED, String.valueOf(error.getMessage()));
            }
        });
    }

    private void askWithPrompt(long question) {
        new BiometricPrompt.Builder(this)
                .setTitle("Unlock Splitty")
                .setAllowedAuthenticators(
                        Authenticators.BIOMETRIC_STRONG | Authenticators.DEVICE_CREDENTIAL)
                .build()
                .authenticate(new CancellationSignal(), getMainExecutor(),
                        new BiometricPrompt.AuthenticationCallback() {
            @Override public void onAuthenticationSucceeded(
                    BiometricPrompt.AuthenticationResult result) {
                nativeAnswered(question, CONFIRMED, null);
            }

            @Override public void onAuthenticationError(int code, CharSequence reason) {
                switch (code) {
                    case BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED:
                        nativeAnswered(question, DECLINED, null);
                        break;
                    case BiometricPrompt.BIOMETRIC_ERROR_CANCELED:
                        nativeAnswered(question, INTERRUPTED, null);
                        break;
                    default:
                        nativeAnswered(question, FAILED, String.valueOf(reason));
                }
            }
        });
    }

    /** Before API 30 the prompt cannot fall back to the PIN and still release the key. */
    @SuppressWarnings("deprecation")
    private void askWithCredential(long question) {
        Intent page = getSystemService(KeyguardManager.class)
                .createConfirmDeviceCredentialIntent("Unlock Splitty", null);
        if (page == null) {
            nativeAnswered(question, FAILED, "The device has no screen lock.");
            return;
        }
        // The number of the question is the request's: the answer can come to an
        // activity that was made anew meanwhile.
        startActivityForResult(page, (int) question);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        nativeAnswered(request, result == Activity.RESULT_OK ? CONFIRMED : DECLINED, null);
    }
}
