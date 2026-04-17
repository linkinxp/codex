use std::fmt;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::Ipv6Addr;
use std::str::FromStr;

use schemars::JsonSchema;
use schemars::SchemaGenerator;
use schemars::schema::Schema;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpCidr {
    V4(Ipv4Cidr),
    V6(Ipv6Cidr),
}

impl IpCidr {
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self, ip) {
            (Self::V4(cidr), IpAddr::V4(ip)) => cidr.contains(ip),
            (Self::V6(cidr), IpAddr::V6(ip)) => cidr.contains(ip),
            _ => false,
        }
    }
}

impl fmt::Display for IpCidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::V4(cidr) => write!(f, "{cidr}"),
            Self::V6(cidr) => write!(f, "{cidr}"),
        }
    }
}

impl FromStr for IpCidr {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (raw_ip, raw_prefix) = value
            .split_once('/')
            .ok_or_else(|| format!("CIDR must include a prefix length: {value}"))?;
        let ip = raw_ip
            .parse::<IpAddr>()
            .map_err(|err| format!("invalid CIDR address `{raw_ip}`: {err}"))?;
        let prefix = raw_prefix
            .parse::<u8>()
            .map_err(|err| format!("invalid CIDR prefix `{raw_prefix}`: {err}"))?;

        match ip {
            IpAddr::V4(ip) => Ok(Self::V4(Ipv4Cidr::new(ip, prefix)?)),
            IpAddr::V6(ip) => Ok(Self::V6(Ipv6Cidr::new(ip, prefix)?)),
        }
    }
}

impl Serialize for IpCidr {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for IpCidr {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for IpCidr {
    fn schema_name() -> String {
        "IpCidr".to_string()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        String::json_schema(generator)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ipv4Cidr {
    network: Ipv4Addr,
    prefix: u8,
}

impl Ipv4Cidr {
    fn new(ip: Ipv4Addr, prefix: u8) -> Result<Self, String> {
        if prefix > 32 {
            return Err(format!("IPv4 prefix length must be <= 32, got {prefix}"));
        }

        Ok(Self {
            network: Ipv4Addr::from(apply_ipv4_mask(u32::from(ip), prefix)),
            prefix,
        })
    }

    fn contains(&self, ip: Ipv4Addr) -> bool {
        apply_ipv4_mask(u32::from(ip), self.prefix) == u32::from(self.network)
    }
}

impl fmt::Display for Ipv4Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ipv6Cidr {
    network: Ipv6Addr,
    prefix: u8,
}

impl Ipv6Cidr {
    fn new(ip: Ipv6Addr, prefix: u8) -> Result<Self, String> {
        if prefix > 128 {
            return Err(format!("IPv6 prefix length must be <= 128, got {prefix}"));
        }

        Ok(Self {
            network: Ipv6Addr::from(apply_ipv6_mask(u128::from(ip), prefix)),
            prefix,
        })
    }

    fn contains(&self, ip: Ipv6Addr) -> bool {
        apply_ipv6_mask(u128::from(ip), self.prefix) == u128::from(self.network)
    }
}

impl fmt::Display for Ipv6Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

fn apply_ipv4_mask(ip: u32, prefix: u8) -> u32 {
    match prefix {
        0 => 0,
        32 => ip,
        _ => {
            let shift = 32_u32 - u32::from(prefix);
            ip & (!0_u32 << shift)
        }
    }
}

fn apply_ipv6_mask(ip: u128, prefix: u8) -> u128 {
    match prefix {
        0 => 0,
        128 => ip,
        _ => {
            let shift = 128_u32 - u32::from(prefix);
            ip & (!0_u128 << shift)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IpCidr;
    use pretty_assertions::assert_eq;
    use std::net::IpAddr;
    use std::str::FromStr;

    #[test]
    fn ipv4_cidr_normalizes_and_matches_members() {
        let cidr = IpCidr::from_str("10.1.2.3/16").expect("valid IPv4 CIDR");

        assert_eq!(cidr.to_string(), "10.1.0.0/16");
        assert!(cidr.contains(IpAddr::from([10, 1, 99, 4])));
        assert!(!cidr.contains(IpAddr::from([10, 2, 0, 1])));
    }

    #[test]
    fn ipv6_cidr_normalizes_and_matches_members() {
        let cidr = IpCidr::from_str("2001:db8::1234/64").expect("valid IPv6 CIDR");

        assert_eq!(cidr.to_string(), "2001:db8::/64");
        assert!(cidr.contains(
            "2001:db8::beef"
                .parse::<IpAddr>()
                .expect("valid IPv6 address")
        ));
        assert!(!cidr.contains(
            "2001:db9::1"
                .parse::<IpAddr>()
                .expect("valid IPv6 address")
        ));
    }

    #[test]
    fn cidr_requires_prefix_length() {
        let err = IpCidr::from_str("10.1.0.0").expect_err("missing prefix should fail");

        assert_eq!(err, "CIDR must include a prefix length: 10.1.0.0");
    }
}
