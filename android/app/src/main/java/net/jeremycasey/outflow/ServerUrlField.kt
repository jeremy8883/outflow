package net.jeremycasey.outflow

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier

/**
 * The server-URL input, shared by the first-run setup screen and the app
 * settings. Free text plus an autocomplete dropdown of previously used hosts
 * ([AppPrefs.hostHistory]) — switching between the production URL and a LAN dev
 * box shouldn't mean retyping either.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ServerUrlField(
    value: String,
    onValueChange: (String) -> Unit,
    history: List<String>,
    modifier: Modifier = Modifier,
) {
    var expanded by remember { mutableStateOf(false) }
    val typed = value.trim().trimEnd('/')
    // Filter as the user types, but when the field holds a known host (the
    // settings screen opens with the current one) offer all the *others* —
    // filtering by the current value would leave nothing to switch to.
    val suggestions = if (typed.isEmpty() || typed in history) {
        history.filter { it != typed }
    } else {
        history.filter { it.contains(typed, ignoreCase = true) }
    }
    val open = expanded && suggestions.isNotEmpty()
    ExposedDropdownMenuBox(
        expanded = open,
        onExpandedChange = { expanded = it },
        modifier = modifier,
    ) {
        OutlinedTextField(
            value = value,
            onValueChange = { onValueChange(it); expanded = true },
            label = { Text("Server URL") },
            // Cleartext is allowed for LAN dev boxes, but plain http:// to a
            // public host would send the password and ledger in the clear.
            supportingText = if (ServerOrigin.isInsecurePublic(value)) {
                {
                    Text(
                        "Not encrypted: http:// sends your login and data in plain text. Use https:// unless this is your home network.",
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            } else {
                null
            },
            placeholder = { Text("https://outflow.example.com") },
            singleLine = true,
            trailingIcon = if (history.isEmpty()) {
                null
            } else {
                { ExposedDropdownMenuDefaults.TrailingIcon(expanded = open) }
            },
            modifier = Modifier.fillMaxWidth().menuAnchor(MenuAnchorType.PrimaryEditable),
        )
        ExposedDropdownMenu(expanded = open, onDismissRequest = { expanded = false }) {
            suggestions.forEach { host ->
                DropdownMenuItem(
                    text = { Text(host) },
                    onClick = { onValueChange(host); expanded = false },
                )
            }
        }
    }
}
