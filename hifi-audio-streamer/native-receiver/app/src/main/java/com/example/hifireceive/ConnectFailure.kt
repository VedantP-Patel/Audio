package com.example.hifireceive

/**
 * C4/U3: why a connection attempt failed, in terms a listener can act on.
 *
 * The app used to have exactly one failure string — `"Failed to connect to $ip"` — for
 * every distinct cause: no broadcaster on the network, a broadcaster found but not
 * accepting connections, an audio device the engine could not open, and a PIN that does
 * not name a live room. Those four call for four different actions from the user, and
 * three of them are not "check the IP address". Worse, that string was written into the
 * same variable the speech-to-text callback owned, so it survived only until the
 * microphone produced a word.
 *
 * Each case carries its own remedy because the remedy is the point: an error that does
 * not tell the user what to do next is a spinner with different wording.
 */
sealed interface ConnectFailure {
    /** What went wrong, one short sentence. */
    val message: String

    /** What to do about it. Shown under [message], smaller. */
    val hint: String

    /** Nothing on the network answered, and no address was supplied by hand. */
    data object NoBroadcasterFound : ConnectFailure {
        override val message = "No broadcaster found on this network"
        override val hint =
            "Start the desktop app on the same Wi-Fi, or tap Connect and enter its IP address."
    }

    /** An address was supplied or discovered, but nothing is listening on it. */
    data class Unreachable(val ip: String) : ConnectFailure {
        override val message = "$ip did not answer"
        override val hint =
            "Check the address, and that the desktop app is running and not blocked by a firewall."
    }

    /**
     * Discovery succeeded and the native engine still refused to start — which is a
     * local audio-device failure, not a network one, so pointing the user at their
     * router would send them the wrong way.
     */
    data class EngineStartFailed(val ip: String) : ConnectFailure {
        override val message = "Could not start the audio engine"
        override val hint = "Another app may hold exclusive use of the audio output. Try again."
    }

    /**
     * The engine is up and connected and no audio has arrived.
     *
     * Almost always the PIN: the server relays unicast audio only to receivers that
     * registered against a live room, and a receiver with a stale or mistyped PIN is
     * left on the multicast group alone — which most access points filter, so it is
     * silent. Indistinguishable from a working connection without this check, which is
     * why the app watched a connected engine play nothing and said it was fine.
     */
    data class NoAudioAfterConnect(val ip: String) : ConnectFailure {
        override val message = "Connected to $ip but no audio is arriving"
        override val hint = "The session PIN may be wrong or expired. Re-enter the PIN shown by the broadcaster."
    }

    /** A sealed stream with no room key. Distinct because the fix is a paste, not a retry. */
    data object RoomKeyMissing : ConnectFailure {
        override val message = "This stream is encrypted"
        override val hint = "Paste the receiver link or the 64-character room key from the broadcaster."
    }
}
