import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

val keystorePropertiesFile = rootProject.file("keystore.properties")
val keystoreProperties = Properties().apply {
    if (keystorePropertiesFile.exists()) {
        keystorePropertiesFile.inputStream().use { load(it) }
    }
}

// Release signing comes from android/keystore.properties when it exists, otherwise from the
// environment. Values are never printed.
val releaseSigning: Map<String, String?> = mapOf(
    "storeFile" to "JYROXA_ANDROID_KEYSTORE_FILE",
    "storePassword" to "JYROXA_ANDROID_KEYSTORE_PASSWORD",
    "keyAlias" to "JYROXA_ANDROID_KEY_ALIAS",
    "keyPassword" to "JYROXA_ANDROID_KEY_PASSWORD"
).mapValues { (property, variable) ->
    val value = if (keystorePropertiesFile.exists()) {
        keystoreProperties.getProperty(property)
    } else {
        providers.environmentVariable(variable).orNull
    }
    value?.takeIf { it.isNotBlank() }
}
val releaseStoreFile = releaseSigning["storeFile"]?.let { rootProject.file(it) }
val releaseSigningReady = releaseSigning.values.none { it == null } && releaseStoreFile?.isFile == true

// Fail closed: without signing, Gradle would write app-release-unsigned.apk and report success.
gradle.taskGraph.whenReady {
    val packagesRelease = allTasks.any {
        it.project == project && (it.name == "packageRelease" || it.name == "packageReleaseBundle")
    }
    if (packagesRelease && !releaseSigningReady) {
        throw GradleException(
            "Release signing is not configured: provide android/keystore.properties " +
                "(storeFile, storePassword, keyAlias, keyPassword) or the JYROXA_ANDROID_KEYSTORE_FILE, " +
                "JYROXA_ANDROID_KEYSTORE_PASSWORD, JYROXA_ANDROID_KEY_ALIAS and JYROXA_ANDROID_KEY_PASSWORD " +
                "environment variables. The keystore file must exist."
        )
    }
}

android {
    namespace = "com.jyroxa.app"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.fetchlumo.app"
        minSdk = 24
        targetSdk = 34
        versionCode = 16
        versionName = "0.2.0-rc.1"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        vectorDrawables {
            useSupportLibrary = true
        }

        ndk {
            abiFilters.addAll(listOf("armeabi-v7a", "arm64-v8a", "x86_64"))
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    signingConfigs {
        create("release") {
            if (releaseSigningReady) {
                keyAlias = releaseSigning["keyAlias"]
                keyPassword = releaseSigning["keyPassword"]
                storeFile = releaseStoreFile
                storePassword = releaseSigning["storePassword"]
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            if (releaseSigningReady) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
        debug {
            applicationIdSuffix = ".debug"
            isDebuggable = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
        freeCompilerArgs += listOf(
            "-opt-in=androidx.compose.material3.ExperimentalMaterial3Api",
            "-opt-in=kotlinx.coroutines.ExperimentalCoroutinesApi"
        )
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
        jniLibs {
            useLegacyPackaging = false
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.activity.compose)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.ui)
    implementation(libs.androidx.ui.graphics)
    implementation(libs.androidx.ui.tooling.preview)
    implementation(libs.androidx.material3)
    implementation(libs.androidx.material.icons.extended)
    implementation(libs.androidx.navigation.compose)

    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.androidx.work.runtime.ktx)

    testImplementation(libs.junit)
    androidTestImplementation(libs.androidx.junit)
    androidTestImplementation(libs.androidx.espresso.core)
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.ui.test.junit4)
    debugImplementation(libs.androidx.ui.tooling)
    debugImplementation(libs.androidx.ui.test.manifest)
}

/**
 * Gradle task to build the jyroxa-ffi Rust library using cargo-ndk
 * into app/src/main/jniLibs for armeabi-v7a, arm64-v8a, x86, and x86_64.
 */
tasks.register<Exec>("buildCargoNdk") {
    group = "rust"
    description = "Compiles crates/jyroxa-ffi for Android ABIs using cargo-ndk into src/main/jniLibs"

    val ffiDir = file("${project.rootDir}/../crates/jyroxa-ffi")
    val jniOutDir = file("${project.projectDir}/src/main/jniLibs")

    workingDir = ffiDir
    // The GNU-host rustc wrapper in .cargo/config.toml is for Windows targets only.
    environment("RUSTC_WRAPPER", "")
    environment("CARGO_BUILD_RUSTC_WRAPPER", "")
    commandLine(
        "cargo", "ndk",
        "-t", "armeabi-v7a",
        "-t", "arm64-v8a",
        "-t", "x86_64",
        "-o", jniOutDir.absolutePath,
        "build", "--release"
    )

    doFirst {
        if (!jniOutDir.exists()) {
            jniOutDir.mkdirs()
        }
        println("Building Rust FFI cdylib with cargo-ndk into ${jniOutDir.absolutePath}...")
    }
}

// Build the native library before any variant merges jniLibs (debug and release).
tasks.named("preBuild") {
    dependsOn("buildCargoNdk")
}

tasks.register<Copy>("exportReleaseApk") {
    group = "distribution"
    description = "Copy signed release APK to dist/Fetchlumo-<version>-universal.apk"
    dependsOn("assembleRelease")
    val version = android.defaultConfig.versionName
    from(layout.buildDirectory.dir("outputs/apk/release"))
    into(rootProject.file("../dist"))
    include("app-release.apk")
    rename { "Fetchlumo-${version}-universal.apk" }
}
