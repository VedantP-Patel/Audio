package com.example.hifireceive;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.util.Log;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;

public class AudioEngine {
    private static final String TAG = "AudioEngine";
    private AudioTrack audioTrack;
    private boolean isPlaying = false;

    private int currentSampleRate = 48000;
    private int currentChannelCount = 2;
    private int lastBufferSizeInBytes = 0;
    private float masterVolume = 1.0f;
    private float balance = 0.0f; // -1.0 (Left) to +1.0 (Right)

    public void start(int sampleRate, int channelCount) {
        if (isPlaying) return;
        currentSampleRate = sampleRate;
        currentChannelCount = channelCount;
        initAudioTrack(sampleRate, channelCount);
    }

    private void initAudioTrack(int sampleRate, int channelCount) {
        if (audioTrack != null) {
            audioTrack.stop();
            audioTrack.release();
        }

        int channelMask = (channelCount == 1) ? AudioFormat.CHANNEL_OUT_MONO : AudioFormat.CHANNEL_OUT_STEREO;

        AudioFormat format = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                .setSampleRate(sampleRate)
                .setChannelMask(channelMask)
                .build();

        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();

        int minBufferSize = AudioTrack.getMinBufferSize(sampleRate, channelMask, AudioFormat.ENCODING_PCM_FLOAT);
        lastBufferSizeInBytes = minBufferSize * 2; // Low-latency 2x buffer

        audioTrack = new AudioTrack.Builder()
                .setAudioAttributes(attrs)
                .setAudioFormat(format)
                .setBufferSizeInBytes(lastBufferSizeInBytes)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .build();

        applyVolumeAndBalance();

        audioTrack.play();
        isPlaying = true;
        Log.i(TAG, "AudioTrack started natively at " + sampleRate + "Hz, Low Latency Mode.");
    }

    public void setVolume(float volume) {
        this.masterVolume = Math.max(0.0f, Math.min(1.0f, volume));
        applyVolumeAndBalance();
    }

    public void setBalance(float balance) {
        this.balance = Math.max(-1.0f, Math.min(1.0f, balance));
        applyVolumeAndBalance();
    }

    private void applyVolumeAndBalance() {
        if (audioTrack == null) return;
        float left = masterVolume * (balance > 0 ? (1.0f - balance) : 1.0f);
        float right = masterVolume * (balance < 0 ? (1.0f + balance) : 1.0f);
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.LOLLIPOP) {
            audioTrack.setVolume(masterVolume);
        } else {
            audioTrack.setStereoVolume(left, right);
        }
    }

    public int getSampleRate() { return currentSampleRate; }
    public int getBufferSizeInBytes() { return lastBufferSizeInBytes; }
    public float getBufferLatencyMs() {
        if (currentSampleRate <= 0) return 0f;
        // 4 bytes per float, 2 channels = 8 bytes per frame
        int frames = lastBufferSizeInBytes / 8;
        return (frames * 1000f) / currentSampleRate;
    }

    public void writeBinaryChunk(byte[] pcmBytes) {
        if (!isPlaying || pcmBytes == null) return;

        // Find the start of the PacketCodec header.
        int start = 0;
        if (pcmBytes.length > 8 && pcmBytes[0] == 4 && (pcmBytes[1] & 0x1F) > 0 && (pcmBytes[1] & 0x1F) <= 5) {
            start = 1;
        }

        if (pcmBytes.length < start + 8) return;

        int formatTag = pcmBytes[start] & 0x1F;
        boolean hasPtp = (pcmBytes[start] & 0x20) != 0;
        int headerLen = hasPtp ? 16 : 8;
        
        int offset = start + headerLen;
        if (pcmBytes.length <= offset) return;

        if (formatTag != 1 && formatTag != 3) {
            return; // Support Float32 (1) and Float64 (3)
        }

        int chunkSampleRate = (pcmBytes[start + 1] & 0xFF) | 
                              ((pcmBytes[start + 2] & 0xFF) << 8) | 
                              ((pcmBytes[start + 3] & 0xFF) << 16);

        if (chunkSampleRate > 0 && chunkSampleRate != currentSampleRate) {
            currentSampleRate = chunkSampleRate;
            initAudioTrack(currentSampleRate, currentChannelCount);
        }

        if (audioTrack == null) return;

        int dataLength = pcmBytes.length - offset;
        float[] floatArray;

        if (formatTag == 1) {
            ByteBuffer bb = ByteBuffer.wrap(pcmBytes, offset, dataLength).order(ByteOrder.LITTLE_ENDIAN);
            FloatBuffer fb = bb.asFloatBuffer();
            floatArray = new float[fb.limit()];
            fb.get(floatArray);
        } else {
            ByteBuffer bb = ByteBuffer.wrap(pcmBytes, offset, dataLength).order(ByteOrder.LITTLE_ENDIAN);
            java.nio.DoubleBuffer db = bb.asDoubleBuffer();
            floatArray = new float[db.limit()];
            for (int i = 0; i < floatArray.length; i++) {
                floatArray[i] = (float) db.get(i);
            }
        }

        audioTrack.write(floatArray, 0, floatArray.length, AudioTrack.WRITE_BLOCKING);
    }

    public void stop() {
        isPlaying = false;
        if (audioTrack != null) {
            audioTrack.stop();
            audioTrack.release();
            audioTrack = null;
        }
    }
}
