# Fix Unresolved Reference for Icons.AutoMirrored.Filled.List

The build is failing because `Icons.AutoMirrored.Filled.List` is not being resolved correctly, likely due to a mismatch between the expected receiver and the available icon definitions, or missing dependencies for extended icons.

## Proposed Changes

### [Component: UI]

#### [MODIFY] [MainActivity.kt](file:///D:/Audio/hifi-audio-streamer/native-receiver/app/src/main/java/com/example/hifireceive/MainActivity.kt)
- Change `Icons.AutoMirrored.Filled.List` to `Icons.Default.List` to resolve the receiver type mismatch.

### [Component: Build Configuration]

#### [MODIFY] [libs.versions.toml](file:///D:/Audio/hifi-audio-streamer/native-receiver/gradle/libs.versions.toml)
- Add `androidx-compose-material-icons-extended` to the library definitions to ensure all used icons (like `Build` and `List`) are available.

#### [MODIFY] [app/build.gradle.kts](file:///D:/Audio/hifi-audio-streamer/native-receiver/app/build.gradle.kts)
- Add the `material-icons-extended` dependency.

## Verification Plan

### Automated Tests
- Run `./gradlew :app:compileDebugKotlin` to verify the fix.
