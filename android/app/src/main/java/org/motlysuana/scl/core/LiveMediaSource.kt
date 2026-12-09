package org.motlysuana.scl.core

import android.media.MediaDataSource
import androidx.annotation.Keep
import java.io.IOException
import java.util.concurrent.atomic.AtomicLong

@Keep
internal class LiveMediaSource : MediaDataSource() {
    private val handle = AtomicLong()
    private external fun nativeOpenStream(track: Long): Long
    private external fun nativeReadStreamAt(id: Long, position: Long, buffer: ByteArray, offset: Int, size: Int): Int
    private external fun nativeGetStreamSize(id: Long): Long
    private external fun nativeCloseStream(id: Long)

    fun open(track: Long): Boolean {
        val id = nativeOpenStream(track)
        handle.set(id)
        return id != 0L
    }

    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
        val count = nativeReadStreamAt(handle.get(), position, buffer, offset, size)
        if (count < -1) throw IOException("Audio prefix unavailable")
        return count
    }

    override fun getSize(): Long = nativeGetStreamSize(handle.get())
    override fun close() {
        val id = handle.getAndSet(0)
        if (id != 0L) nativeCloseStream(id)
    }
}
