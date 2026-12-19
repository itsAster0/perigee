# JNI looks these up by name. Native methods are covered by the Android default rules.
-keep class dev.perigee.spike.ffi.*Callbacks { public static <methods>; }
-keep class dev.perigee.spike.ffi.BoltFfiErrorBufferException { <init>(byte[]); }
