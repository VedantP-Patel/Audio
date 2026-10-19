# R8 keep rules for the release build.
#
# `app/build.gradle.kts` names this file in `proguardFiles(...)`, so it must exist
# or the release variant fails to configure. It was previously an empty
# (zero-byte) file, which meant the rules below were missing entirely.

# The Rust core binds its JNI entry points statically, by symbol name:
#   pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(..)
# There is no RegisterNatives call, so the JVM resolves `startEngineNative` by
# mangling the *runtime* class name. If R8 renames AudioEngine or any of its
# `external fun` declarations, every lookup fails with UnsatisfiedLinkError at
# the first connect — a release-only crash that debug builds never show.
-keep class com.example.hifireceive.AudioEngine { *; }

# Same contract for any other class that grows native methods later. The AGP
# default (proguard-android-optimize.txt) carries an equivalent rule, but this
# does not depend on that file's contents.
-keepclasseswithmembernames class * {
    native <methods>;
}

# Native code writes results back through caller-allocated float[] arrays
# (getFftSpectrumDataNative, getStreamStatsNative). Those need no keep rule, but
# the foreground service and its manifest-declared components do: they are
# instantiated reflectively by the framework, never referenced from Kotlin.
-keep class com.example.hifireceive.AudioService { *; }

# Kotlin coroutines / Compose ship their own consumer rules via AAR metadata;
# nothing extra is required here.
