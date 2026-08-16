package com.example.hifireceive

import android.content.Context
import java.io.File
import java.io.FileOutputStream

object AssetExtractor {
    fun extractAssets(context: Context, assetName: String, targetDir: File) {
        if (!targetDir.exists()) targetDir.mkdirs()
        
        val assets = context.assets.list(assetName) ?: return
        if (assets.isEmpty()) {
            val outFile = File(targetDir, assetName.substringAfterLast("/"))
            context.assets.open(assetName).use { input ->
                FileOutputStream(outFile).use { output ->
                    input.copyTo(output)
                }
            }
        } else {
            val destDir = File(targetDir, assetName.substringAfterLast("/"))
            destDir.mkdirs()
            for (asset in assets) {
                extractAssets(context, "$assetName/$asset", destDir)
            }
        }
    }
}
