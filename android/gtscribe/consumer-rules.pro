# Native code looks these up by name: the native methods, the
# GtscribeException(int, String) constructor and PartialListener.onPartial.
-keep class dev.alltech.gtscribe.** { *; }
-keepclassmembers class * implements dev.alltech.gtscribe.Gtscribe$PartialListener { void onPartial(java.lang.String); }
