package com.example.hifireceive;

import android.animation.ArgbEvaluator;
import android.animation.ValueAnimator;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.MenuItem;
import android.view.View;
import android.widget.EditText;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.TextView;
import androidx.annotation.NonNull;
import androidx.appcompat.app.AppCompatActivity;
import com.google.android.material.bottomnavigation.BottomNavigationView;
import com.google.android.material.card.MaterialCardView;
import com.google.android.material.navigation.NavigationBarView;

public class MainActivity extends AppCompatActivity {

    private EditText ipInput;
    private EditText pinInput;
    private MaterialCardView connectBtn;
    private TextView connectBtnText;
    private TextView prevBtn;
    private TextView nextBtn;
    private TextView statusText;
    private TextView formatBadge;
    private TextView bitrateVal;
    private TextView latencyVal;
    private TextView syncVal;
    private TextView bitDepthVal;
    private SeekBar trimSlider;
    private TextView trimText;
    private SeekBar balanceSlider;
    private TextView balanceText;
    private View muteBtn;
    private DualWaveformView dualWaveformView;
    private TextView waveformStatus;
    private TextView streamTimer;
    private TextView logConsole;
    private ScrollView logScrollView;

    // Pages
    private View pagePlayer;
    private View pageMetrics;
    private View pageLogs;
    private View pageInstructions;
    private BottomNavigationView bottomNav;

    private SharedPreferences prefs;
    private boolean isConnectedState = false;
    private boolean isMuted = false;
    private int currentStatusColor = Color.parseColor("#8C8375");

    // Live Stream Timer
    private int streamSeconds = 0;
    private Handler timerHandler = new Handler(Looper.getMainLooper());
    private Runnable timerRunnable = new Runnable() {
        @Override
        public void run() {
            if (isConnectedState) {
                streamSeconds++;
                int min = streamSeconds / 60;
                int sec = streamSeconds % 60;
                if (streamTimer != null) {
                    streamTimer.setText(String.format(java.util.Locale.US, "%02d:%02d", min, sec));
                }
                timerHandler.postDelayed(this, 1000);
            }
        }
    };

    private final BroadcastReceiver connectedReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null || intent.getAction() == null) return;
            String action = intent.getAction();
            if (action.equals("com.example.hifireceive.CONNECTED")) {
                setConnectedUI(true);
            } else if (action.equals("com.example.hifireceive.DISCONNECTED")) {
                setReconnectingUI();
            } else if (action.equals("com.example.hifireceive.LOG")) {
                String log = intent.getStringExtra("log_message");
                if (log != null && logConsole != null) {
                    appendLog(log);
                }
            }
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);

        // Bind Views
        ipInput = findViewById(R.id.ip_input);
        pinInput = findViewById(R.id.pin_input);
        connectBtn = findViewById(R.id.connect_btn);
        connectBtnText = findViewById(R.id.connect_btn_text);
        prevBtn = findViewById(R.id.prev_btn);
        nextBtn = findViewById(R.id.next_btn);
        statusText = findViewById(R.id.status_text);
        formatBadge = findViewById(R.id.format_badge);
        bitrateVal = findViewById(R.id.bitrate_val);
        latencyVal = findViewById(R.id.latency_val);
        syncVal = findViewById(R.id.sync_val);
        bitDepthVal = findViewById(R.id.bit_depth_val);
        trimSlider = findViewById(R.id.trim_slider);
        trimText = findViewById(R.id.trim_text);
        balanceSlider = findViewById(R.id.balance_slider);
        balanceText = findViewById(R.id.balance_text);
        muteBtn = findViewById(R.id.mute_btn);
        dualWaveformView = findViewById(R.id.dual_waveform_view);
        waveformStatus = findViewById(R.id.waveform_status);
        streamTimer = findViewById(R.id.stream_timer);
        logConsole = findViewById(R.id.log_console);
        logScrollView = findViewById(R.id.log_scroll_view);

        pagePlayer = findViewById(R.id.page_player);
        pageMetrics = findViewById(R.id.page_metrics);
        pageLogs = findViewById(R.id.page_logs);
        pageInstructions = findViewById(R.id.page_instructions);
        bottomNav = findViewById(R.id.bottom_navigation);

        prefs = getSharedPreferences("HiFiPrefs", MODE_PRIVATE);
        String savedIp = prefs.getString("server_ip", "");
        String savedPin = prefs.getString("server_pin", "123456");
        ipInput.setText(savedIp);
        pinInput.setText(savedPin);

        // Navigation setup
        bottomNav.setOnItemSelectedListener(new NavigationBarView.OnItemSelectedListener() {
            @Override
            public boolean onNavigationItemSelected(@NonNull MenuItem item) {
                int itemId = item.getItemId();
                pagePlayer.setVisibility(itemId == R.id.nav_player ? View.VISIBLE : View.GONE);
                pageMetrics.setVisibility(itemId == R.id.nav_metrics ? View.VISIBLE : View.GONE);
                pageLogs.setVisibility(itemId == R.id.nav_logs ? View.VISIBLE : View.GONE);
                pageInstructions.setVisibility(itemId == R.id.nav_guide ? View.VISIBLE : View.GONE);
                return true;
            }
        });

        connectBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                if (isConnectedState) {
                    stopStreamingService();
                } else {
                    String ip = ipInput.getText().toString().trim();
                    String pin = pinInput.getText().toString().trim();
                    if (!ip.isEmpty()) {
                        prefs.edit().putString("server_ip", ip).putString("server_pin", pin).apply();
                        startStreamingService(ip, pin);
                    }
                }
            }
        });

        if (prevBtn != null) {
            prevBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    appendLog("Prev Track / Re-sync requested.");
                }
            });
        }

        if (nextBtn != null) {
            nextBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    appendLog("Next Track / Channel cycle requested.");
                }
            });
        }

        trimSlider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar seekBar, int progress, boolean fromUser) {
                float db = (progress - 12) * 0.5f;
                trimText.setText(String.format(java.util.Locale.US, "%.1f dB", db));
            }

            @Override
            public void onStartTrackingTouch(SeekBar seekBar) {}

            @Override
            public void onStopTrackingTouch(SeekBar seekBar) {}
        });

        balanceSlider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar seekBar, int progress, boolean fromUser) {
                int bal = progress - 10; // -10 (L) to +10 (R)
                if (bal == 0) {
                    balanceText.setText("CENTER");
                } else if (bal < 0) {
                    balanceText.setText("LEFT " + Math.abs(bal) * 10 + "%");
                } else {
                    balanceText.setText("RIGHT " + bal * 10 + "%");
                }
            }

            @Override
            public void onStartTrackingTouch(SeekBar seekBar) {}

            @Override
            public void onStopTrackingTouch(SeekBar seekBar) {}
        });
    }

    @Override
    protected void onStart() {
        super.onStart();
        IntentFilter filter = new IntentFilter();
        filter.addAction("com.example.hifireceive.CONNECTED");
        filter.addAction("com.example.hifireceive.DISCONNECTED");
        filter.addAction("com.example.hifireceive.LOG");

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(connectedReceiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(connectedReceiver, filter);
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        unregisterReceiver(connectedReceiver);
    }

    private void animateTextColor(final TextView textView, int fromColor, int toColor) {
        ValueAnimator colorAnimation = ValueAnimator.ofObject(new ArgbEvaluator(), fromColor, toColor);
        colorAnimation.setDuration(500); // Smooth 500ms transition
        colorAnimation.addUpdateListener(new ValueAnimator.AnimatorUpdateListener() {
            @Override
            public void onAnimationUpdate(ValueAnimator animator) {
                textView.setTextColor((Integer) animator.getAnimatedValue());
            }
        });
        colorAnimation.start();
    }

    private void appendLog(String log) {
        String time = new java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.US).format(new java.util.Date());
        logConsole.append("[" + time + "] " + log + "\n");
        logScrollView.post(new Runnable() {
            @Override
            public void run() {
                logScrollView.fullScroll(View.FOCUS_DOWN);
            }
        });
    }

    private void startStreamingService(String ip, String pin) {
        Intent serviceIntent = new Intent(this, NetworkStreamer.class);
        serviceIntent.putExtra("server_ip", ip);
        serviceIntent.putExtra("server_pin", pin);

        statusText.setText("Connecting to " + ip + "...");
        int targetCyan = Color.parseColor("#06B6D4");
        animateTextColor(statusText, currentStatusColor, targetCyan);
        currentStatusColor = targetCyan;

        appendLog("Initiating stream connection to " + ip + " (PIN: " + (pin.isEmpty() ? "Auto" : pin) + ")...");

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(serviceIntent);
        } else {
            startService(serviceIntent);
        }
    }

    private void stopStreamingService() {
        Intent serviceIntent = new Intent(this, NetworkStreamer.class);
        stopService(serviceIntent);
        appendLog("Stream service stopped by user.");
        setConnectedUI(false);
    }

    private void setConnectedUI(boolean connected) {
        isConnectedState = connected;
        if (connected) {
            statusText.setText("🟢 Broadcasting Live • 32-Bit Float");
            int targetGreen = Color.parseColor("#10B981");
            animateTextColor(statusText, currentStatusColor, targetGreen);
            currentStatusColor = targetGreen;

            connectBtnText.setText("⏸");

            bitrateVal.setText("6246 kbps");
            latencyVal.setText("11.6 ms");
            syncVal.setText("100% PQS");
            bitDepthVal.setText("32-Bit Float");
            formatBadge.setText("32-Bit Float • 48.0 kHz");
            waveformStatus.setText("STREAMING ACTIVE");
            dualWaveformView.startAnimation();

            // Start stream duration timer
            streamSeconds = 0;
            timerHandler.removeCallbacks(timerRunnable);
            timerHandler.post(timerRunnable);
        } else {
            statusText.setText("Disconnected • Tap Play");
            int targetGray = Color.parseColor("#8C8375");
            animateTextColor(statusText, currentStatusColor, targetGray);
            currentStatusColor = targetGray;

            connectBtnText.setText("▶");

            bitrateVal.setText("0 kbps");
            latencyVal.setText("-- ms");
            syncVal.setText("Offline");
            bitDepthVal.setText("Offline");
            waveformStatus.setText("STATIONARY");
            dualWaveformView.stopAnimation();

            // Stop stream duration timer
            timerHandler.removeCallbacks(timerRunnable);
            streamSeconds = 0;
            if (streamTimer != null) streamTimer.setText("00:00");
        }
    }

    private void setReconnectingUI() {
        statusText.setText("🟡 Reconnecting to Broadcaster...");
        int targetAmber = Color.parseColor("#F59E0B");
        animateTextColor(statusText, currentStatusColor, targetAmber);
        currentStatusColor = targetAmber;
        syncVal.setText("Syncing...");
        appendLog("Connection lost. Retrying in 3 seconds...");
    }
}
