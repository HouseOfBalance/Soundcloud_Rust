package org.motlysuana.scl.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LiveSeekTest {
    @Test fun seekNeedsKnownLengthAndDecoderHeadroom() {
        assertFalse(bufferedForForwardSeek(5_000, 30_000, -1))
        assertFalse(bufferedForForwardSeek(5_000, 0, 1000))
        assertFalse(bufferedForForwardSeek(8_001, 20_000, 500))
        assertTrue(bufferedForForwardSeek(8_000, 20_000, 500))
    }
}
