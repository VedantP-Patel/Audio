package com.example.hifireceive;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.Handler;
import android.os.Looper;
import android.util.AttributeSet;
import android.view.View;
import androidx.annotation.Nullable;
import java.util.Random;

public class DualWaveformView extends View {

    private Paint paintBar;
    private boolean isAnimating = false;
    private float[] barHeights = new float[14];
    private Random random = new Random();
    private Handler handler = new Handler(Looper.getMainLooper());

    private final Runnable animateRunnable = new Runnable() {
        @Override
        public void run() {
            if (isAnimating) {
                for (int i = 0; i < barHeights.length; i++) {
                    barHeights[i] = 0.2f + random.nextFloat() * 0.75f;
                }
                invalidate();
                handler.postDelayed(this, 80); // Smooth ~12 FPS audio wave bounce
            }
        }
    };

    public DualWaveformView(Context context) {
        super(context);
        init();
    }

    public DualWaveformView(Context context, @Nullable AttributeSet attrs) {
        super(context, attrs);
        init();
    }

    public DualWaveformView(Context context, @Nullable AttributeSet attrs, int defStyleAttr) {
        super(context, attrs, defStyleAttr);
        init();
    }

    private void init() {
        paintBar = new Paint(Paint.ANTI_ALIAS_FLAG);
        paintBar.setColor(0xFFFFFFFF); // Pure White bars on Sunshine Yellow background
        paintBar.setStrokeCap(Paint.Cap.ROUND);

        float[] basePattern = {0.3f, 0.5f, 0.8f, 0.4f, 0.9f, 0.6f, 0.3f, 0.7f, 1.0f, 0.6f, 0.4f, 0.8f, 0.5f, 0.3f};
        System.arraycopy(basePattern, 0, barHeights, 0, Math.min(basePattern.length, barHeights.length));
    }

    public void startAnimation() {
        if (!isAnimating) {
            isAnimating = true;
            handler.post(animateRunnable);
        }
    }

    public void stopAnimation() {
        isAnimating = false;
        handler.removeCallbacks(animateRunnable);
        float[] basePattern = {0.3f, 0.5f, 0.8f, 0.4f, 0.9f, 0.6f, 0.3f, 0.7f, 1.0f, 0.6f, 0.4f, 0.8f, 0.5f, 0.3f};
        System.arraycopy(basePattern, 0, barHeights, 0, Math.min(basePattern.length, barHeights.length));
        invalidate();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        int width = getWidth();
        int height = getHeight();

        if (width == 0 || height == 0) return;

        int numBars = barHeights.length;
        float barGap = 6f;
        float totalGaps = barGap * (numBars - 1);
        float barWidth = Math.min(8f, (width - getPaddingLeft() - getPaddingRight() - totalGaps) / numBars);
        float centerY = height / 2f;
        float maxBarHeight = (height - getPaddingTop() - getPaddingBottom()) / 2f - 2f;

        paintBar.setStrokeWidth(barWidth);

        float totalWidth = numBars * barWidth + totalGaps;
        float startX = (width - totalWidth) / 2f + barWidth / 2f;

        for (int i = 0; i < numBars; i++) {
            float x = startX + i * (barWidth + barGap);
            float h = barHeights[i] * maxBarHeight;
            canvas.drawLine(x, centerY - h, x, centerY + h, paintBar);
        }
    }
}
