# Walkthrough - Fixed "jlink executable does not exist" Build Error

The build was failing because Gradle was using a JRE from the IDE extension that lacked the `jlink` tool. I resolved this by forcing Gradle to use a full JDK installed on the system and updating the project to compatible SDK versions.

## Changes Made

### Environment Configuration

#### [MODIFY] [gradle.properties](file:///D:/Audio/hifi-audio-streamer/native-receiver/gradle.properties)
- Added `org.gradle.java.home=C\:/Program Files/Java/jdk-25` to ensure Gradle uses a full JDK containing `jlink`.
- Verified that `org.gradle.configuration-cache=true` works with the new setup.

### Build Configuration

#### [MODIFY] [app/build.gradle.kts](file:///D:/Audio/hifi-audio-streamer/native-receiver/app/build.gradle.kts)
- Updated `compileSdk` to **37** and `targetSdk` to **35**. This was necessary because newer versions of `androidx.activity` and `androidx.core` required higher SDK levels.
- Updated `compileOptions` to use `JavaVersion.VERSION_21` to align with the JDK and AGP 9.3.1 requirements.

## Verification Results

### Automated Tests
- Successfully ran `./gradlew :app:assembleDebug`.
- Verified that the build works both with a fresh daemon and when loading from the configuration cache.

> [!TIP]
> If you encounter similar issues in the future, ensure that `org.gradle.java.home` points to a full **JDK** (not a JRE) and that you restart the Gradle daemon using `./gradlew --stop`.
