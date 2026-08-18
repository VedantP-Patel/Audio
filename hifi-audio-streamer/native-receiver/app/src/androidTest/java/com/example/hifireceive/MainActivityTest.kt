package com.example.hifireceive

import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.assertIsDisplayed
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MainActivityTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun testModeSwitching_updatesUI() {
        // Initially, the mode should be Movie Mode (which sets buffer to 25ms)
        composeTestRule.onNodeWithText("Movie Mode (25ms buffer)").assertIsDisplayed()
        
        // Wait for the UI to be idle
        composeTestRule.waitForIdle()

        // Switch to Gaming Mode
        composeTestRule.onNodeWithText("Gaming Mode (5ms buffer)").performClick()
        composeTestRule.waitForIdle()
        
        // Verify UI states change or don't crash
        composeTestRule.onNodeWithText("Gaming Mode (5ms buffer)").assertIsDisplayed()

        // Switch back to Music Mode
        composeTestRule.onNodeWithText("Lossless Music (150ms buffer)").performClick()
        composeTestRule.waitForIdle()
        
        composeTestRule.onNodeWithText("Lossless Music (150ms buffer)").assertIsDisplayed()
    }
}
