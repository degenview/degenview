package es.nico.degenview;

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
// Typed text is *not* handled here: `android-activity` already keeps the IME's `TextInputState` up
// to date through GameActivity's own `InputConnection`, and the library reads it directly
// (`src/app/input.rs`).
public class MainActivity extends GameActivity {
    static {
        // The library `cargo ndk` put in `jniLibs`; its name is the crate's, without the prefix
        // and suffix the platform adds.
        System.loadLibrary("degenview");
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
