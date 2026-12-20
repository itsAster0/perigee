# JNI looks these up by name. Native methods are covered by the Android default rules.
-keep class dev.perigee.boltffi.generated.*Callbacks { public static <methods>; }
-keep class dev.perigee.boltffi.generated.BoltFfiErrorBufferException { <init>(byte[]); }
