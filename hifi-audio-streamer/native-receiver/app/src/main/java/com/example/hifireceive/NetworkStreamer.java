package com.example.hifireceive;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

import android.os.Handler;
import android.os.Looper;

import androidx.core.app.NotificationCompat;

import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okio.ByteString;

import java.util.Timer;
import java.util.TimerTask;
import java.util.concurrent.TimeUnit;

public class NetworkStreamer extends Service {
    private static final String TAG = "NetworkStreamer";
    private static final String CHANNEL_ID = "HiFiStreamerChannel";
    
    private OkHttpClient client;
    private WebSocket webSocket;
    private String currentIp = "";
    private String currentPin = "";
    private AudioEngine audioEngine;
    private Timer pingTimer;
    
    private boolean isNextChunkAudio = false;
    
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable reconnectRunnable = () -> {
        if (currentIp != null && !currentIp.isEmpty()) {
            connectWebSocket(currentIp);
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        createNotificationChannel();
        audioEngine = new AudioEngine();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null) {
            String ip = intent.getStringExtra("server_ip");
            String pin = intent.getStringExtra("server_pin");
            if (ip != null) currentIp = ip;
            if (pin != null) currentPin = pin;
        }

        Notification notification = new NotificationCompat.Builder(this, CHANNEL_ID)
                .setContentTitle("Hi-Fi Receiver")
                .setContentText("Connected to " + currentIp + (currentPin.isEmpty() ? "" : " (PIN: " + currentPin + ")"))
                .setSmallIcon(R.mipmap.ic_launcher)
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .build();

        startForeground(1, notification);

        if (currentIp != null && !currentIp.isEmpty()) {
            connectWebSocket(currentIp);
        }

        return START_NOT_STICKY;
    }

    private void broadcastLog(String message) {
        Intent intent = new Intent("com.example.hifireceive.LOG");
        intent.putExtra("log_message", message);
        intent.setPackage(getPackageName());
        sendBroadcast(intent);
    }

    private void connectWebSocket(String ip) {
        if (webSocket != null) {
            webSocket.cancel();
        }

        client = new OkHttpClient.Builder()
                .readTimeout(0, TimeUnit.MILLISECONDS)
                .build();

        // Engine.IO v4 WebSocket URL
        String url = "ws://" + ip + ":3002/socket.io/?EIO=4&transport=websocket";
        broadcastLog("Connecting to " + url + "...");
        Request request = new Request.Builder().url(url).build();

        webSocket = client.newWebSocket(request, new WebSocketListener() {
            @Override
            public void onOpen(WebSocket webSocket, Response response) {
                Log.i(TAG, "WebSocket Opened");
                broadcastLog("✔ WebSocket Connection Established");
                Intent intent = new Intent("com.example.hifireceive.CONNECTED");
                intent.setPackage(getPackageName());
                sendBroadcast(intent);
            }

            @Override
            public void onMessage(WebSocket webSocket, String text) {
                Log.d(TAG, "WS Msg: " + text);
                if (text.startsWith("0")) {
                    // Engine.IO OPEN, send Socket.IO CONNECT (40)
                    webSocket.send("40{\"version\":\"7.0.0\"}");
                    broadcastLog("➜ Sent Socket.IO Connect (v7.0.0)");

                    // Send Join Room with PIN
                    String joinPayload = "42[\"join-receiver\",{\"pin\":\"" + currentPin.trim() + "\",\"sessionId\":\"native-android\"}]";
                    webSocket.send(joinPayload);
                    broadcastLog("➜ Sent join-receiver (PIN: " + (currentPin.isEmpty() ? "Auto" : currentPin) + ")");

                    // Start Engine.IO PING loop
                    startPingLoop();

                    // Start audio engine
                    audioEngine.start(44100, 2);
                    broadcastLog("✔ AudioEngine started (44.1kHz Stereo PCM_FLOAT)");
                } else if (text.equals("2")) {
                    // Engine.IO PING from server -> Reply with PONG
                    webSocket.send("3");
                } else if (text.startsWith("42") || text.startsWith("45")) {
                    // Socket.IO event
                    if (text.contains("audio-stream-chunk")) {
                        isNextChunkAudio = true;
                    } else if (text.contains("\"join-error\"")) {
                        Log.e(TAG, "Join Error received from server: " + text);
                        broadcastLog("❌ Join Error: " + text);
                        webSocket.cancel(); // Force reconnect
                    } else if (text.contains("\"receiver-registered\"")) {
                        Log.i(TAG, "Successfully joined room!");
                        broadcastLog("🎉 Successfully joined room! Stream active.");
                    }
                }
            }

            @Override
            public void onMessage(WebSocket webSocket, ByteString bytes) {
                if (isNextChunkAudio) {
                    isNextChunkAudio = false;
                    audioEngine.writeBinaryChunk(bytes.toByteArray());
                }
            }

            @Override
            public void onClosed(WebSocket ws, int code, String reason) {
                if (webSocket != ws) return;
                Log.i(TAG, "WebSocket Closed: " + reason);
                scheduleReconnect();
            }

            @Override
            public void onFailure(WebSocket ws, Throwable t, Response response) {
                if (webSocket != ws) return;
                Log.e(TAG, "WebSocket Failure", t);
                scheduleReconnect();
            }
        });
    }
    
    private void scheduleReconnect() {
        Log.i(TAG, "Scheduling reconnect in 3 seconds...");
        Intent intent = new Intent("com.example.hifireceive.DISCONNECTED");
        intent.setPackage(getPackageName());
        sendBroadcast(intent);
        if (pingTimer != null) pingTimer.cancel();
        
        handler.removeCallbacks(reconnectRunnable);
        handler.postDelayed(reconnectRunnable, 3000);
    }

    private void startPingLoop() {
        if (pingTimer != null) pingTimer.cancel();
        pingTimer = new Timer();
        pingTimer.scheduleAtFixedRate(new TimerTask() {
            @Override
            public void run() {
                if (webSocket != null) {
                    webSocket.send("2"); // Engine.IO PING
                }
            }
        }, 20000, 20000);
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel = new NotificationChannel(
                    CHANNEL_ID,
                    "Hi-Fi Streaming Service",
                    NotificationManager.IMPORTANCE_HIGH
            );
            NotificationManager manager = getSystemService(NotificationManager.class);
            if (manager != null) {
                manager.createNotificationChannel(channel);
            }
        }
    }

    @Override
    public void onDestroy() {
        super.onDestroy();
        if (pingTimer != null) pingTimer.cancel();
        if (webSocket != null) webSocket.cancel();
        if (audioEngine != null) audioEngine.stop();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
