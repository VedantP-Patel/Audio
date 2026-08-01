package com.example.hifireceive;

import android.animation.ObjectAnimator;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.view.View;
import android.view.animation.DecelerateInterpolator;
import androidx.appcompat.app.AppCompatActivity;
import com.google.android.material.card.MaterialCardView;

public class SplashActivity extends AppCompatActivity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_splash);

        // Entrance animations: whole card slides down, play button pops in
        View yellowCard = findViewById(R.id.splash_card);
        MaterialCardView playBtn = findViewById(R.id.splash_play_btn);

        if (yellowCard != null) {
            yellowCard.setTranslationY(-80f);
            yellowCard.setAlpha(0.6f);
            yellowCard.animate()
                .translationY(0f)
                .alpha(1f)
                .setDuration(600)
                .setInterpolator(new DecelerateInterpolator())
                .start();
        }

        if (playBtn != null) {
            playBtn.setAlpha(0f);
            playBtn.setScaleX(0.5f);
            playBtn.setScaleY(0.5f);
            playBtn.animate()
                .alpha(1f)
                .scaleX(1f)
                .scaleY(1f)
                .setStartDelay(350)
                .setDuration(400)
                .setInterpolator(new DecelerateInterpolator())
                .start();

            playBtn.setOnClickListener(v -> {
                // Animate play button press then transition to MainActivity
                playBtn.animate()
                    .scaleX(0.88f)
                    .scaleY(0.88f)
                    .setDuration(100)
                    .withEndAction(() -> {
                        playBtn.animate()
                            .scaleX(1f)
                            .scaleY(1f)
                            .setDuration(80)
                            .withEndAction(this::goToPlayer)
                            .start();
                    })
                    .start();
            });
        }
    }

    private void goToPlayer() {
        Intent intent = new Intent(this, MainActivity.class);
        startActivity(intent);
        // Smooth slide-in transition from right
        overridePendingTransition(R.anim.slide_in_right, R.anim.slide_out_left);
    }
}
