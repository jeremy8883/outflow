package net.jeremycasey.outflow.lock

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/**
 * Opaque full-screen cover shown while the app lock is engaged (composed over
 * the live WebView in MainActivity, in place of the content elsewhere). Fires
 * the system unlock sheet as soon as it appears; the button is the retry path
 * after a cancelled prompt. Deliberately no auto-refire on resume — a
 * cancelled device-credential screen bounces through onResume, and
 * re-prompting there would trap the user in a prompt loop.
 */
@Composable
fun LockScreen(onRequestUnlock: () -> Unit) {
    LaunchedEffect(Unit) { onRequestUnlock() }
    Surface(modifier = Modifier.fillMaxSize()) {
        Column(
            modifier = Modifier.fillMaxSize().padding(24.dp),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(Icons.Filled.Lock, contentDescription = null, modifier = Modifier.size(48.dp))
            Text(
                "Outflow is locked",
                style = MaterialTheme.typography.headlineSmall,
                modifier = Modifier.padding(top = 16.dp),
            )
            Button(
                onClick = onRequestUnlock,
                modifier = Modifier.padding(top = 24.dp),
            ) { Text("Unlock") }
        }
    }
}
