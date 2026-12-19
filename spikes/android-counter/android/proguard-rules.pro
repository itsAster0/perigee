# JNI looks these up by name. Native methods are covered by the Android default rules.
-keep class dev.perigee.spike.counter.ffi.*Callbacks { public static <methods>; }
-keep class dev.perigee.spike.counter.ffi.BoltFfiErrorBufferException { <init>(byte[]); }
