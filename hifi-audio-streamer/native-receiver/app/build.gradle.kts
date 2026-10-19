import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

android {
    namespace = "com.example.hifireceive"
    compileSdk = 37

    defaultConfig {
        applicationId = "com.example.hifireceive"
        minSdk = 28
        targetSdk = 37
        versionCode = 900
        versionName = "9.0.0"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        // x86_64 was missing here while both build_rust_android.ps1 and the CI job
        // compile `cargo ndk -t x86_64`: the .so landed in jniLibs and was then
        // silently dropped at packaging time, so the APK could not install on any
        // x86_64 emulator and the third of the Rust build cost was wasted.
        ndk {
            abiFilters.add("arm64-v8a")
            abiFilters.add("armeabi-v7a")
            abiFilters.add("x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }


    // Per-ABI APKs. The universal APK is ~55 MB, and roughly half of that is three
    // copies of native code — `libhifi_receive_core.so` plus the `liboboe.so` and
    // `libc++_shared.so` that come with it — of which any given device loads exactly
    // one set. `useLegacyPackaging = false` below stops them being *extracted* on
    // install, but they are still downloaded and still occupy the APK.
    //
    // `isUniversalApk = true` keeps the combined artifact as well, because it is the
    // one that can be handed to an unknown device: sideloading the wrong per-ABI APK
    // fails at install time with INSTALL_FAILED_NO_MATCHING_ABIS. CI globs
    // `outputs/apk/release/*.apk`, so it publishes all four.
    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a", "x86_64")
            isUniversalApk = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }
    
    buildFeatures {
        compose = true
        prefab = true
    }
    
    packaging {
        jniLibs.useLegacyPackaging = false // FIX(F4): Don't extract .so files to disk, saving 50% install size
    }
}

// Gradle has no idea the Rust crate exists. `native-receiver/rust-core` is built by
// `cargo ndk` into `app/src/main/jniLibs`, those `.so` files are checked in, and
// nothing connected the two — so `assembleRelease` packaged whatever binary happened
// to be sitting in that directory. That is not a hypothetical: at the time this task
// was added, `rust-core/src/lib.rs` was newer than every checked-in `.so`, so a local
// release build shipped native code older than the source it was built from, silently.
//
// CI already runs the same command before `assembleRelease`; this makes a local build
// behave the same way. When cargo-ndk is absent the build still works off the
// checked-in binaries — the point is that it now says so instead of being quiet.
val rustAbis = listOf("arm64-v8a", "armeabi-v7a", "x86_64")

/** The NDK cargo-ndk should use. Gradle's `sdk.dir` and `ANDROID_HOME` disagree on some machines. */
fun resolveNdkHome(): String? {
    System.getenv("ANDROID_NDK_HOME")?.takeIf { it.isNotBlank() }?.let { return it }
    System.getenv("ANDROID_NDK_ROOT")?.takeIf { it.isNotBlank() }?.let { return it }
    val roots = listOfNotNull(
        project.findProperty("sdk.dir") as String?,
        // `Properties` is imported at the top of this file rather than written out
        // as `java.util.Properties`: inside a Kotlin DSL script `java` resolves to
        // the Java plugin accessor, so the fully-qualified name does not compile.
        runCatching {
            Properties().apply {
                rootProject.file("local.properties").inputStream().use { load(it) }
            }.getProperty("sdk.dir")
        }.getOrNull(),
        System.getenv("ANDROID_HOME"),
        System.getenv("ANDROID_SDK_ROOT")
    )
    for (root in roots) {
        val ndkDir = File(root, "ndk")
        val stable = ndkDir.listFiles()?.filter { it.isDirectory && !it.name.startsWith("30.") }?.maxByOrNull { it.name }
        if (stable != null) return stable.absolutePath
        val newest = ndkDir.listFiles()?.filter { it.isDirectory }?.maxByOrNull { it.name }
        if (newest != null) return newest.absolutePath
    }
    return null
}

/** The CMake binary directory inside the Android SDK for native dependency builds (e.g. Opus/CMake). */
fun resolveCmakeBin(): String? {
    val roots = listOfNotNull(
        project.findProperty("sdk.dir") as String?,
        runCatching {
            Properties().apply {
                rootProject.file("local.properties").inputStream().use { load(it) }
            }.getProperty("sdk.dir")
        }.getOrNull(),
        System.getenv("ANDROID_HOME"),
        System.getenv("ANDROID_SDK_ROOT"),
        System.getenv("LOCALAPPDATA")?.let { "$it/Android/Sdk" }
    )
    for (root in roots) {
        val cmakeDir = File(root, "cmake")
        val newest = cmakeDir.listFiles()?.filter { it.isDirectory }?.maxByOrNull { it.name }
        if (newest != null) {
            val bin = File(newest, "bin")
            if (bin.isDirectory) return bin.absolutePath
        }
    }
    return null
}

val cargoNdkBinary: File? = run {
    val cargoHome = System.getenv("CARGO_HOME")
        ?: (System.getenv("USERPROFILE") ?: System.getenv("HOME"))?.let { "$it/.cargo" }
    cargoHome?.let { home ->
        listOf("cargo-ndk.exe", "cargo-ndk").map { File("$home/bin/$it") }.firstOrNull { it.exists() }
    }
}

val buildRustJni = tasks.register<Exec>("buildRustJni") {
    group = "build"
    description = "Compiles native-receiver/rust-core into app/src/main/jniLibs for every packaged ABI."
    workingDir = file("${projectDir}/../rust-core")

    val jniLibs = file("src/main/jniLibs").absolutePath
    val argv = mutableListOf("cargo", "ndk")
    rustAbis.forEach { argv += listOf("-t", it) }
    argv += listOf("-o", jniLibs, "build", "--release")
    commandLine(argv)

    // `target/debug/incremental` filled this machine's disk once already, and a
    // release build has no use for it.
    environment("CARGO_INCREMENTAL", "0")
    resolveNdkHome()?.let { ndk ->
        environment("ANDROID_NDK_HOME", ndk)
        environment("ANDROID_NDK_ROOT", ndk)
    }
    environment("CMAKE_GENERATOR", "Ninja")
    resolveCmakeBin()?.let { cmakeBin ->
        val currentPath = System.getenv("PATH") ?: ""
        environment("PATH", "$cmakeBin${File.pathSeparator}$currentPath")
    }

    onlyIf {
        val ndk = resolveNdkHome()
        when {
            cargoNdkBinary == null -> {
                logger.warn(
                    "buildRustJni: cargo-ndk not found — packaging the checked-in " +
                        "libhifi_receive_core.so unchanged. If you edited anything under " +
                        "native-receiver/rust-core, this APK will not contain it. " +
                        "Install with: cargo install cargo-ndk --locked"
                )
                false
            }
            ndk == null -> {
                logger.warn(
                    "buildRustJni: no Android NDK found under sdk.dir/ANDROID_HOME and " +
                        "ANDROID_NDK_HOME is unset — packaging the checked-in " +
                        "libhifi_receive_core.so unchanged."
                )
                false
            }
            else -> true
        }
    }
}

// `mergeReleaseJniLibFolders` / `mergeDebugJniLibFolders` are the tasks that read
// `src/main/jniLibs`, so the Rust build has to finish before they run.
tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }
    .configureEach { dependsOn(buildRustJni) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.ui)
    implementation(libs.androidx.ui.graphics)
    implementation(libs.androidx.ui.tooling.preview)
    implementation(libs.androidx.material3)
    implementation(libs.extended.icons)
    
    implementation(libs.oboe)
    implementation(libs.material)
    implementation(libs.androidx.appcompat)

    testImplementation(libs.junit)
    androidTestImplementation(libs.androidx.junit)
    androidTestImplementation(libs.androidx.espresso.core)
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.ui.test.junit4)
    debugImplementation(libs.androidx.ui.tooling)
    debugImplementation(libs.androidx.ui.test.manifest)
}