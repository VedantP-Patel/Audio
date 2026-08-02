# Implementation Plan - Fix "jlink executable does not exist" Error

The build fails because Gradle is using a JRE (Java Runtime Environment) provided by the IDE's extension, which lacks the `jlink` tool required by the Android Gradle Plugin (AGP) for system module processing. AGP requires a full JDK (Java Development Kit).

## User Review Required

> [!IMPORTANT]
> The project is currently using **AGP 9.3.1**, which is an extremely high version (likely an experimental or custom build). This version strictly requires a modern JDK (Java 17 or 21).

> [!NOTE]
> We will configure the project to use a specific Java Toolchain. This will allow Gradle to download a proper JDK automatically via the `foojay` plugin if it cannot find a suitable one locally.

## Proposed Changes

### Build Configuration

#### [MODIFY] [app/build.gradle.kts](file:///D:/Audio/hifi-audio-streamer/native-receiver/app/build.gradle.kts)
- Add the `java` toolchain block to specify Java 21.
- Update `compileOptions` and `kotlinOptions` to use Java 17 or 21 to match the toolchain requirements of modern AGP.

#### [MODIFY] [gradle.properties](file:///D:/Audio/hifi-audio-streamer/native-receiver/gradle.properties)
- (Optional) Disable `org.gradle.configuration-cache` temporarily to ensure toolchain detection runs fresh, then re-enable if desired.
- Increase memory if needed for the JDK image transformation.

#### [MODIFY] [gradle-daemon-jvm.properties](file:///D:/Audio/hifi-audio-streamer/native-receiver/gradle/gradle-daemon-jvm.properties)
- Verify or update the `toolchainVersion` to 21 to ensure the Gradle daemon itself runs on a compatible JDK.

## Verification Plan

### Automated Tests
- Run `./gradlew :app:assembleDebug` to verify the build completes without the `jlink` error.
- Verify that `JdkImageTransform` succeeds.

### Manual Verification
- Check the Gradle output to see if it downloads a new JDK via Foojay.
