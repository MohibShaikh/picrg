//! Runs a model: numbers in, scores out.
//!
//! ONNX Runtime does this everywhere except on Mac, where it returns wrong scores for
//! these models. Mac uses rten instead, which is slower but right.

use anyhow::Result;

/// What a model returned. Read it in groups of `group`, the size of its last dimension.
pub struct Scores {
    pub values: Vec<f32>,
    pub group: usize,
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;
    use ort::{environment::Environment, inputs, session::Session, value::Tensor};

    pub struct Engine(Environment);

    impl Engine {
        pub fn new() -> Result<Engine> {
            Ok(Engine(ort::init().with_telemetry(false).build()?))
        }

        pub fn load(&self, model: &'static [u8], threads: usize) -> Result<Model> {
            let session = || -> ort::Result<Session> {
                Session::builder(&self.0)?
                    .with_intra_threads(threads)?
                    .commit_from_memory(model)
            };
            Ok(Model(session()?))
        }
    }

    pub struct Model(Session);

    impl Model {
        pub fn run(&mut self, shape: [usize; 4], pixels: Vec<f32>) -> Result<Scores> {
            let input = Tensor::from_array((shape, pixels))?;
            let output = self.0.run(inputs![input])?;
            let (shape, scores) = output[0].try_extract_tensor::<f32>()?;
            Ok(Scores {
                values: scores.to_vec(),
                group: shape[shape.len() - 1] as usize,
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use rten::{RunOptions, ThreadPool, Value};
    use rten_tensor::{NdTensor, Tensor, prelude::*};
    use std::sync::Arc;

    pub struct Engine;

    impl Engine {
        pub fn new() -> Result<Engine> {
            Ok(Engine)
        }

        pub fn load(&self, model: &'static [u8], threads: usize) -> Result<Model> {
            let mut options = rten::ModelOptions::with_all_ops();
            Ok(Model {
                model: options.prepack_weights(true).load_static_slice(model)?,
                threads: Arc::new(ThreadPool::with_num_threads(threads)),
            })
        }
    }

    pub struct Model {
        model: rten::Model,
        threads: Arc<ThreadPool>,
    }

    impl Model {
        pub fn run(&mut self, shape: [usize; 4], pixels: Vec<f32>) -> Result<Scores> {
            let input = Value::from(NdTensor::from_data(shape, pixels));
            let options = RunOptions::default().with_thread_pool(Some(self.threads.clone()));
            let output = self.model.run_one(input.into(), Some(options))?;
            let scores: Tensor<f32> = output.try_into()?;
            Ok(Scores {
                group: scores.size(scores.ndim() - 1),
                values: scores.into_data(),
            })
        }
    }
}

pub use imp::{Engine, Model};
