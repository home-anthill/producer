use std::cmp;
use std::time::{Duration, Instant};

use anyhow::Context;
use paho_mqtt::Message;
use tracing::{error, info};

/// Initial delay between reconnection attempts.
const INITIAL_BACKOFF_SECS: u64 = 2;
/// Maximum delay between reconnection attempts (cap for exponential growth).
const MAX_BACKOFF_SECS: u64 = 300;
/// Maximum total time spent retrying before the process crashes.
/// Kubernetes will then restart the pod with its own backoff policy.
const MAX_RECONNECT_DURATION_SECS: u64 = 600;

const AMQP_TIMEOUT: Duration = Duration::from_secs(60);

use producer::amqp::AmqpClient;
use producer::config::{Env, init};
use producer::errors::message_error::MessageError;
use producer::mqtt::get_bytes_from_payload;
use producer::mqtt::mqtt_client::MqttClient;
use producer::mqtt::mqtt_config::MqttConfig;
use producer::mqtt::mqtt_options::MqttOptions;

const TOPICS: &[&str] = &[
    "sensors/+/temperature",
    "sensors/+/temperature-status",
    "sensors/+/humidity",
    "sensors/+/light",
    "sensors/+/motion",
    "sensors/+/airquality",
    "sensors/+/airpressure",
    "sensors/+/iaq",
    "sensors/+/voc",
    "sensors/+/eco2",
    "sensors/+/pm1",
    "sensors/+/pm25",
    "sensors/+/pm4",
    "sensors/+/pm10",
    "sensors/+/voc-index",
    "sensors/+/nox-index",
    "sensors/+/altitude",
    "sensors/+/co2",
    "sensors/+/level",
    "sensors/+/ph",
    "sensors/+/mode",
    "sensors/+/online",
];

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // 1. Init logger and env
    let env: Env = init();

    // 2. Init RabbitMQ
    info!(target: "app", "Initializing RabbitMQ...");
    let mut amqp_client = AmqpClient::new(
        env.amqp_uri.clone(),
        env.amqp_queue_name.clone(),
        env.amqp_hmac_secret.clone(),
    );
    // adds deadline to AMQP connect
    tokio::time::timeout(AMQP_TIMEOUT, amqp_client.connect(false))
        .await
        .context("RabbitMQ: setup timed out")?
        .context("RabbitMQ: cannot connect")?;

    // 3. Init MQTT
    info!(target: "app", "Initializing MQTT...");
    let mqtt_config: MqttConfig = MqttConfig::new(&env);
    let mqtt_opts = MqttOptions::new(&mqtt_config).context("MQTT: cannot create MqttOptions")?;
    let mut mqtt_client = MqttClient::new(mqtt_opts).context("MQTT: cannot create client")?;

    // Retry connect with exponential backoff until the broker is reachable
    let start = Instant::now();
    let mut backoff = Duration::from_secs(INITIAL_BACKOFF_SECS);
    loop {
        // Retry failed subscriptions without reconnecting if MQTT is still connected.
        let result = async {
            if !mqtt_client.is_connected() {
                mqtt_client.connect().await?;
            }
            mqtt_client.subscribe(TOPICS).await
        }
        .await;
        match result {
            Ok(()) => break,
            Err(err) => {
                let elapsed = start.elapsed().as_secs();
                if start.elapsed() > Duration::from_secs(MAX_RECONNECT_DURATION_SECS) {
                    error!(target: "app", "MQTT connection failed after {elapsed} seconds, giving up");
                    return Err(anyhow::anyhow!("MQTT: connection timed out after {elapsed} seconds"));
                }
                let secs = backoff.as_secs();
                error!(target: "app", "MQTT setup error, retrying in {secs} seconds: {err:?}");
                tokio::time::sleep(backoff).await;
                backoff = cmp::min(backoff * 2, Duration::from_secs(MAX_BACKOFF_SECS));
            }
        }
    }

    // 4. Wait for incoming MQTT messages
    info!(target: "app", "Waiting for incoming MQTT messages");
    while let Some(msg_opt) = mqtt_client.get_next_message().await {
        // Use separate deadlines for RabbitMQ publish and MQTT reconnect.
        // Exit on timeout so Kubernetes can restart the producer.
        let timeout = if msg_opt.is_some() {
            AMQP_TIMEOUT
        } else {
            Duration::from_secs(MAX_RECONNECT_DURATION_SECS)
        };
        let result = tokio::time::timeout(
            timeout,
            process_mqtt_message(
                msg_opt.as_ref(),
                &mut mqtt_client,
                &mut amqp_client,
                &env.amqp_queue_name,
                TOPICS,
            ),
        )
        .await
        .context(if msg_opt.is_some() {
            "RabbitMQ: publish or recovery timed out"
        } else {
            "MQTT: recovery timed out"
        })?;
        if let Err(err) = result {
            error!(target: "app", "listen_for_messages - failed to process MQTT message: {err:?}");
        }
    }
    anyhow::bail!("MQTT: receive stream ended unexpectedly")
}

async fn process_mqtt_message(
    msg_opt: Option<&Message>,
    mqtt_client: &mut MqttClient,
    amqp_client: &mut AmqpClient,
    amqp_queue_name: &str,
    topics: &[&str],
) -> Result<(), anyhow::Error> {
    if let Some(msg) = msg_opt {
        let msg_byte =
            get_bytes_from_payload(msg).ok_or_else(|| anyhow::Error::from(MessageError::EmptyMessageError))?;
        amqp_client.publish_message(amqp_queue_name, &msg_byte).await.map_err(|err| {
            error!(target: "app", "listen_for_messages - Cannot publish AMQP message to queue {amqp_queue_name}. Err ={err:?}");
            anyhow::Error::from(err)
        })
    } else {
        // msg_opt="None" means we were disconnected. Try to reconnect...
        error!(target: "app", "listen_for_messages - Lost connection. Attempting reconnect...");
        let mut backoff = Duration::from_secs(INITIAL_BACKOFF_SECS);
        loop {
            let result = async {
                if !mqtt_client.is_connected() {
                    mqtt_client.reconnect().await?;
                }
                mqtt_client.subscribe(topics).await
            }
            .await;
            match result {
                Ok(()) => {
                    info!(target: "app", "MQTT connection and subscriptions restored");
                    return Ok(());
                }
                Err(err) => {
                    error!(target: "app", "MQTT recovery failed: {err:?}, retrying in {} seconds", backoff.as_secs())
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = cmp::min(backoff * 2, Duration::from_secs(MAX_BACKOFF_SECS));
        }
    }
}

// testing
#[cfg(test)]
mod tests_integration;
