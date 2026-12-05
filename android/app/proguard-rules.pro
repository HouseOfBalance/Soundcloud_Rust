# Keep JNI entrypoint & core models intact across R8 minification
-keep class org.motlysuana.scl.core.** { *; }
-keepclasseswithmembernames class * {
    native <methods>;
}

# Keep ForegroundService & MediaButtonReceiver entrypoints
-keep class org.motlysuana.scl.playback.** { *; }
-keep class org.motlysuana.scl.ui.MainActivity { *; }

# Coroutines & AndroidX Media
-dontwarn kotlinx.coroutines.debug.**
