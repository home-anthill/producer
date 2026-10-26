use serde::{Deserialize, Deserializer, Serialize};

pub trait PayloadTrait {}

fn deserialize_finite_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = f64::deserialize(d)?;
    if !v.is_finite() {
        return Err(serde::de::Error::custom(format!("value must be finite, got {v}")));
    }
    Ok(v)
}

fn deserialize_mode<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = deserialize_finite_f64(d)?;
    if ![-1.0, 0.0, 1.0, 2.0].contains(&value) {
        return Err(serde::de::Error::custom(format!(
            "mode must be one of -1.0, 0.0, 1.0, or 2.0; got {value}"
        )));
    }
    Ok(value)
}

fn deserialize_status<'de, D: Deserializer<'de>>(d: D) -> Result<serde_json::Number, D::Error> {
    let value = serde_json::Number::deserialize(d)?;
    if !value
        .as_f64()
        .is_some_and(|v| v.fract() == 0.0 && (0.0..=5.0).contains(&v))
    {
        return Err(serde::de::Error::custom("status must be an integer from 0 to 5"));
    }
    Ok(value)
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct TemperatureStatus {
    #[serde(deserialize_with = "deserialize_status")]
    pub value: serde_json::Number,
}
impl PayloadTrait for TemperatureStatus {}

macro_rules! payload_type {
    ($name:ident, f64) => {
        #[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
        pub struct $name {
            #[serde(deserialize_with = "deserialize_finite_f64")]
            pub value: f64,
        }
        impl PayloadTrait for $name {}
    };
    ($name:ident, $ty:ty) => {
        #[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
        pub struct $name {
            pub value: $ty,
        }
        impl PayloadTrait for $name {}
    };
}

payload_type!(Temperature, f64);
payload_type!(Humidity, f64);
payload_type!(Light, f64);
payload_type!(AirPressure, f64);
payload_type!(Iaq, f64);
payload_type!(Voc, f64);
payload_type!(Eco2, f64);
payload_type!(Pm1, f64);
payload_type!(Pm25, f64);
payload_type!(Pm4, f64);
payload_type!(Pm10, f64);
payload_type!(VocIndex, f64);
payload_type!(NoxIndex, f64);
payload_type!(Altitude, f64);
payload_type!(Ph, f64);
payload_type!(Co2, f64);
payload_type!(Level, i64);
payload_type!(Motion, i64);
payload_type!(AirQuality, i64);

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct Mode {
    #[serde(deserialize_with = "deserialize_mode")]
    pub value: f64,
}
impl PayloadTrait for Mode {}

payload_type!(Online, bool);
