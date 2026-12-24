# Rust JNI calls and NativeActivity/classloader entrypoints are dynamic. Retain
# all application classes/members byte-for-byte in naming while allowing R8 to
# remove unused transitive SDK utilities (including AndroidX LinkifyCompat's
# obsolete WebView.findAddress reference). Firebase ships its consumer rules.
-keep class com.riseon.cockdex.** { *; }
-keepattributes Signature,InnerClasses,EnclosingMethod
