package dev.splitty;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

/**
 * Keeps the app running while it forwards ports. The system freezes an app soon after another
 * one is shown, and the browser that uses a forward is such another one.
 *
 * <p>The service does nothing itself. It holds the notification that the system asks for, with
 * the forwards and a way to stop them. Everything here runs on the UI thread.
 */
public final class ForwardService extends Service {
    private static final String STOP = "dev.splitty.STOP_FORWARDS";
    private static final String CHANNEL = "forwards";
    private static final int NOTIFICATION = 1;

    /** The service once the system has started it. */
    private static ForwardService running;
    /** The activity whose forwards are shown. One that ends late hides no other's. */
    private static Activity owner;
    /** What to show, or null when nothing is forwarded. */
    private static String title;
    private static String text;

    /** Shows the forwards, and starts the service unless it runs. */
    static void show(Activity activity, String newTitle, String newText) {
        boolean starting = title != null && running == null;
        owner = activity;
        title = newTitle;
        text = newText;
        if (running != null) running.present();
        else if (!starting) start(activity);
    }

    private static void start(Activity activity) {
        try {
            activity.startForegroundService(new Intent(activity, ForwardService.class));
        } catch (IllegalStateException refused) {
            // Only an app on the screen may start one. The forwards work until
            // the system freezes the app, and the native side asks again on return.
            title = null;
            Log.w("splitty", "forwards are not kept in the background: " + refused);
        }
    }

    static void showAgain() {
        if (running != null && title != null) running.present();
    }

    static void hide(Activity activity) {
        if (owner != activity) return;
        owner = null;
        title = null;
        // One that is still starting ends itself: the system insists that it
        // shows its notification first.
        if (running != null) running.end();
    }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (intent != null && STOP.equals(intent.getAction())) {
            try {
                SplittyActivity.nativeStopForwards();
            } catch (UnsatisfiedLinkError notRunning) {
                end();
            }
            return START_NOT_STICKY;
        }
        running = this;
        present();
        if (title == null) end();
        return START_NOT_STICKY;
    }

    private void present() {
        NotificationManager notifications = getSystemService(NotificationManager.class);
        notifications.createNotificationChannel(new NotificationChannel(
                CHANNEL, "Port forwards", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, SplittyActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(this, 0,
                new Intent(this, ForwardService.class).setAction(STOP), PendingIntent.FLAG_IMMUTABLE);
        Notification notification = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_notify_sync_noanim)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .setContentIntent(open)
                .setOngoing(true)
                .addAction(new Notification.Action.Builder(null, "Stop", stop).build())
                .build();
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION, notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION, notification);
        }
    }

    private void end() {
        running = null;
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    /** The user removed the app from the recent ones, which ends its forwards. */
    @Override public void onTaskRemoved(Intent root) {
        end();
    }

    @Override public void onDestroy() {
        if (running == this) running = null;
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }
}
