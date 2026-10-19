package com.example.hifireceive.ui.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.example.hifireceive.ui.theme.TextMuted

/**
 * C4/U3: the connect flow the app did not have.
 *
 * `TARGET_IP` arrived only from the launch intent, and there was no address field
 * anywhere in the UI — so the Android receiver could not be pointed at a broadcaster
 * without `adb am start`. As shipped it was not a usable product; it was a test harness
 * with a visualiser.
 *
 * The address is optional rather than required: automatic discovery works on most
 * networks and asking for an IP first would be a worse default. It is there for the
 * networks where discovery cannot work — multicast filtered at the AP, or a subnet whose
 * gateway is not the sender — which is exactly when the user has no other recourse.
 *
 * @param initialIp the last address that worked, prefilled so a repeat connection on a
 *   network that needs a manual address is one tap rather than fifteen characters.
 */
@Composable
fun ConnectDialog(
    initialPin: String,
    initialIp: String,
    onDismiss: () -> Unit,
    onConnect: (pin: String, ip: String) -> Unit,
) {
    var pin by remember { mutableStateOf(initialPin) }
    var ip by remember { mutableStateOf(initialIp) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Connect to broadcaster") },
        text = {
            Column {
                Text(
                    "Enter the PIN shown by the desktop app. Without it the server will " +
                        "not send this device any audio.",
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted,
                )
                OutlinedTextField(
                    value = pin,
                    onValueChange = { pin = it.filter(Char::isDigit).take(6) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                    label = { Text("Session PIN") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(
                    value = ip,
                    onValueChange = { ip = it.trim() },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                    label = { Text("Address (optional)") },
                    placeholder = { Text("auto-discover") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Text(
                    "Leave blank to search the network. Fill it in if the search fails — " +
                        "some access points block the discovery traffic.",
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted,
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = pin.isNotBlank(),
                onClick = { onConnect(pin, ip) },
            ) { Text("Connect") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
