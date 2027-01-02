use crate::nvidia::{self, Nvml};
use crate::nvidia_smi::{self, NvidiaSmi};
use crate::sensors::AmdCard;
use crate::{LIVE_INTERVAL, Sources};
use nova_resources_api::Vram;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuReading {
    pub busy: Option<f32>,
    pub temperature: Option<f32>,
    pub vram: Option<Vram>,
}

pub enum GpuSource {
    Amd(AmdCard),
    Nvml(Vec<PathBuf>),
    Smi { binary: PathBuf, path_var: String },
}

impl GpuSource {
    pub fn find(sources: &Sources) -> Option<Self> {
        AmdCard::find(&sources.sys_root)
            .map(Self::Amd)
            .or_else(|| nvidia::Library::open(&sources.nvml).map(|_| Self::Nvml(sources.nvml.clone())))
            .or_else(|| {
                nvidia_smi::find(&sources.path_var)
                    .map(|binary| Self::Smi { binary, path_var: sources.path_var.clone() })
            })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Amd(_) => "the driver",
            Self::Nvml(_) => "NVML",
            Self::Smi { .. } => "nvidia-smi",
        }
    }

    pub fn open(&self) -> Result<GpuReader, String> {
        match self {
            Self::Amd(card) => Ok(GpuReader::Amd(card.clone())),
            Self::Nvml(paths) => nvidia::Library::open(paths)
                .ok_or_else(|| "it didn't load again".to_owned())
                .and_then(nvidia::Library::start)
                .map(GpuReader::Nvml),
            Self::Smi { binary, path_var } => {
                NvidiaSmi::start(binary, path_var, LIVE_INTERVAL).map(GpuReader::Smi).map_err(|e| e.to_string())
            }
        }
    }
}

pub enum GpuReader {
    Amd(AmdCard),
    Nvml(Nvml),
    Smi(NvidiaSmi),
}

impl GpuReader {
    pub fn read(&self) -> GpuReading {
        match self {
            Self::Amd(card) => card.read(),
            Self::Nvml(nvml) => nvml.read(),
            Self::Smi(smi) => smi.latest(),
        }
    }
}
