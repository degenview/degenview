// The phone app's shell: a single Activity whose whole content is the Rust library's surface.
// The plugin's version is declared once, in the root build file.
plugins {
    id("com.android.application")
}

android {
    namespace = "es.nico.degenview"
    compileSdk = 35

    // The NDK the workflow installs; keep the two in step (`.github/workflows/android.yml`).
    ndkVersion = "27.2.12479018"

    defaultConfig {
        applicationId = "es.nico.degenview"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = providers.gradleProperty("degenviewVersion").getOrElse("0.6.0")

        ndk {
            // 64-bit ARM only, which is what Google Play has required of a new upload since 2019
            // and what every phone that can run this app has. 32-bit ARM is left out because two
            // places in the code assume a 64-bit target (a `1 << 40` constant and libc's
            // `tm_gmtoff`, an `i64` only there), and patching them would be a fork of upstream
            // code for an ABI nothing modern uses. x86_64 is left out too: it would double the
            // build time to serve emulators, and a phone is what this is for.
            abiFilters += listOf("arm64-v8a")
        }
    }

    buildTypes {
        release {
            // Nothing is shrunk: the Rust library is one symbol table the shell loads, and R8 has
            // nothing to remove from it.
            isMinifyEnabled = false
        }
    }

    // The Rust library is put in `jniLibs` by `cargo ndk` before Gradle runs, so there is no
    // external native build here: Gradle only packages what cargo produced.
    sourceSets["main"].jniLibs.srcDirs("src/main/jniLibs")

    packaging {
        jniLibs {
            // The library is loaded by name; compressing it only slows the first start.
            useLegacyPackaging = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // `GameActivity` is what `android-game-activity` builds its event loop around. Its AAR carries
    // no resources and its POM no dependencies, yet the class extends `AppCompatActivity`: the
    // theme has to be an AppCompat one, so AppCompat is named here rather than left to chance.
    implementation("androidx.games:games-activity:3.0.5")
    implementation("androidx.appcompat:appcompat:1.7.0")

    // Kotlin's standard library folded its jdk7 and jdk8 modules into the main one in 1.8. Two
    // dependencies here bring different generations of it (games-activity 1.8.22, appcompat's
    // resources 1.6.21), whose classes are then found twice. Both names are pointed at the newer
    // library, whose own copies cover what the old modules held.
    configurations.configureEach {
        resolutionStrategy.eachDependency {
            if (requested.group == "org.jetbrains.kotlin" && requested.name.startsWith("kotlin-stdlib")) {
                useVersion("1.8.22")
                because("one kotlin-stdlib in the APK; 1.8 merged the jdk7 and jdk8 modules into it")
            }
        }
    }
}
