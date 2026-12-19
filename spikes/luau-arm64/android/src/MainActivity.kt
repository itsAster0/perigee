package dev.perigee.spike.luau

import android.app.Activity
import android.os.Bundle
import kotlin.concurrent.thread

object Native {
    init { System.loadLibrary("luau_arm64") }
    @JvmStatic external fun run()
}

class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        thread(name = "engine") { Native.run() }
    }
}
