package com.example.hifireceive

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer

class SpeechManager(private val context: Context) {
    private var speechRecognizer: SpeechRecognizer? = null
    private var isListening = false
    private var callback: ((String) -> Unit)? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    private var restartRunnable: Runnable? = null

    fun initModel(onReady: () -> Unit, onError: (String) -> Unit) {
        if (!SpeechRecognizer.isRecognitionAvailable(context)) {
            onError("Speech Recognition not available on this device")
            return
        }
        speechRecognizer = SpeechRecognizer.createSpeechRecognizer(context)
        onReady()
    }

    fun startListening(onTranscriptionUpdate: (String) -> Unit) {
        if (isListening || speechRecognizer == null) return
        isListening = true
        callback = onTranscriptionUpdate

        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
        }

        speechRecognizer?.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {}
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() {
                scheduleRestart(intent, 1500L)
            }

            override fun onError(error: Int) {
                // If silence or error, wait before restarting to avoid repetitive system beeping
                scheduleRestart(intent, 3000L)
            }

            override fun onResults(results: Bundle?) {
                val matches = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                if (!matches.isNullOrEmpty()) {
                    callback?.invoke(matches[0])
                }
                scheduleRestart(intent, 1000L)
            }

            override fun onPartialResults(partialResults: Bundle?) {
                val matches = partialResults?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                if (!matches.isNullOrEmpty()) {
                    callback?.invoke(matches[0])
                }
            }

            override fun onEvent(eventType: Int, params: Bundle?) {}
        })

        try {
            speechRecognizer?.startListening(intent)
        } catch (_: Exception) {}
    }

    private fun scheduleRestart(intent: Intent, delayMs: Long) {
        restartRunnable?.let { mainHandler.removeCallbacks(it) }
        if (!isListening) return
        restartRunnable = Runnable {
            if (isListening) {
                try {
                    speechRecognizer?.cancel()
                    speechRecognizer?.startListening(intent)
                } catch (_: Exception) {}
            }
        }
        mainHandler.postDelayed(restartRunnable!!, delayMs)
    }

    fun stopListening() {
        isListening = false
        restartRunnable?.let { mainHandler.removeCallbacks(it) }
        try {
            speechRecognizer?.stopListening()
            speechRecognizer?.cancel()
        } catch (_: Exception) {}
    }

    fun destroy() {
        stopListening()
        speechRecognizer?.destroy()
        speechRecognizer = null
    }
}
