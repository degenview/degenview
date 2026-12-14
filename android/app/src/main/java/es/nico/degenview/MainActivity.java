package es.nico.degenview;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.view.View;

import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;

import com.google.androidgamesdk.GameActivity;

// The Android shell around the Rust library. `android-activity` starts `android_main` itself, so
// the Activity only has to exist, declare the game-activity theme and hand the surface over.
//
// It measures how much of the screen the system's bars take. The Rust side cannot: the NDK exposes
// the window's content rectangle, which on a phone that draws under the bars is the whole window, so
// the difference comes out zero and the app paints over the status bar, which then cannot be pulled
// down. `WindowInsets` is the API that knows, so the four sides are read here and the library asks
// for them over JNI (`src/safe_area.rs`).
//
// It also moves text to and from the phone's clipboard. `egui-winit` compiles its `arboard` backend
// out on Android (`clipboard.rs`: `not(any(target_os = "android", target_os = "ios"))`) and falls
// back to a `String` inside the process, so the app could copy and paste to itself and nothing
// reached another app. `ClipboardManager` is the real one, so it is read and written here and the
// library goes through JNI (`src/clipboard.rs`).
//
// Typed text is *not* handled here: `android-activity` already keeps the IME's `TextInputState` up
// to date through GameActivity's own `InputConnection`, and the library reads it directly
// (`src/app/input.rs`).
public class MainActivity extends GameActivity {
    static {
        // The library `cargo ndk` put in `jniLibs`; its name is the crate's, without the prefix
        // and suffix the platform adds.
        System.loadLibrary("degenview");
    }

    /// The clipboard, or `null` on a build where the service is missing (never on a phone, but the
    /// call is allowed to answer nothing and the library treats it as "no clipboard").
    private static ClipboardManager clipboard() {
        return (ClipboardManager) CURRENT.getSystemService(Context.CLIPBOARD_SERVICE);
    }

    /// The activity, kept so the static methods above and below can reach a `Context`: a system
    /// service is asked of one, and the library calls these from the render thread with only the
    /// `AndroidApp` handle.
    private static MainActivity CURRENT;

    @Override
    protected void onCreate(android.os.Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        CURRENT = this;
    }

    /// Puts `text` on the phone's clipboard, so another app can paste what DegenView copied.
    ///
    /// `setPrimaryClip` is what every app uses; a phone with no clipboard service (or an OEM that
    /// refuses the call) answers `false` rather than throwing, and the library then copies only
    /// inside itself as it did before.
    public static synchronized boolean setClipboardText(String text) {
        MainActivity activity = CURRENT;
        if (activity == null || text == null) {
            return false;
        }
        try {
            ClipboardManager manager = activity.clipboard();
            if (manager == null) {
                return false;
            }
            manager.setPrimaryClip(ClipData.newPlainText("DegenView", text));
            return true;
        } catch (RuntimeException refused) {
            // Some OEMs throw from their own service instead of answering null; nothing was copied.
            return false;
        }
    }

    /// What the phone's clipboard holds as text, or `null` when it holds nothing or no text.
    ///
    /// A clipboard holding an image, a URI or no clip at all answers `null`: the library pastes only
    /// text, and an empty answer leaves the field as it was.
    public static synchronized String getClipboardText() {
        MainActivity activity = CURRENT;
        if (activity == null) {
            return null;
        }
        try {
            ClipboardManager manager = activity.clipboard();
            if (manager == null || !manager.hasPrimaryClip()) {
                return null;
            }
            ClipData clip = manager.getPrimaryClip();
            if (clip == null || clip.getItemCount() == 0) {
                return null;
            }
            CharSequence text = clip.getItemAt(0).coerceToText(activity);
            return text == null ? null : text.toString();
        } catch (RuntimeException refused) {
            return null;
        }
    }

    /// The insets last measured, in physical pixels.
    private static int insetLeft = 0;
    private static int insetTop = 0;
    private static int insetRight = 0;
    private static int insetBottom = 0;

    /// The display's pixels per point, so the library can turn the insets into points.
    private static float density = 1.0f;

    public static synchronized int getInsetLeft() {
        return insetLeft;
    }

    public static synchronized int getInsetTop() {
        return insetTop;
    }

    public static synchronized int getInsetRight() {
        return insetRight;
    }

    public static synchronized int getInsetBottom() {
        return insetBottom;
    }

    public static synchronized float getDensity() {
        return density;
    }

    @Override
    public void onAttachedToWindow() {
        super.onAttachedToWindow();
        measureInsets();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            measureInsets();
        }
    }

    /// Reads the system bars' room into the statics above. Called whenever the window is attached
    /// or focused, which is when Android recalculates it.
    private void measureInsets() {
        View view = getWindow().getDecorView();
        ViewCompat.setOnApplyWindowInsetsListener(view, (v, windowInsets) -> {
            Insets bars = windowInsets.getInsets(
                    WindowInsetsCompat.Type.systemBars()
                            | WindowInsetsCompat.Type.displayCutout());
            synchronized (MainActivity.class) {
                insetLeft = bars.left;
                insetTop = bars.top;
                insetRight = bars.right;
                insetBottom = bars.bottom;
                density = getResources().getDisplayMetrics().density;
            }
            return windowInsets;
        });
        // Asking once reaches the listener above with the current values.
        ViewCompat.requestApplyInsets(view);
    }
}
