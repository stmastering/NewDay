//! Checked RAII GPU memory accounting.
//! Reserve before allocation, resize to backend-reported size, and hold until release.
use std::sync::{Arc, Mutex};
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum GpuMemoryBudgetError{LockPoisoned,CapacityExceeded{requested:u64,available:u64},SizeOverflow}
impl std::fmt::Display for GpuMemoryBudgetError{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"{self:?}")}}
impl std::error::Error for GpuMemoryBudgetError{}
#[derive(Debug,Default)]struct State{used:u64}
#[derive(Debug)]struct Inner{limit:u64,state:Mutex<State>}
#[derive(Debug,Clone)]pub struct GpuMemoryBudget{inner:Arc<Inner>}
impl GpuMemoryBudget{
pub fn new(limit_bytes:u64)->Self{Self{inner:Arc::new(Inner{limit:limit_bytes,state:Mutex::new(State::default())})}}
pub fn limit_bytes(&self)->u64{self.inner.limit}
pub fn used_bytes(&self)->Result<u64,GpuMemoryBudgetError>{self.inner.state.lock().map(|s|s.used).map_err(|_|GpuMemoryBudgetError::LockPoisoned)}
pub fn available_bytes(&self)->Result<u64,GpuMemoryBudgetError>{self.used_bytes().map(|used|self.inner.limit-used)}
pub fn reserve(&self,bytes:u64)->Result<GpuMemoryReservation,GpuMemoryBudgetError>{let mut s=self.inner.state.lock().map_err(|_|GpuMemoryBudgetError::LockPoisoned)?;let next=s.used.checked_add(bytes).ok_or(GpuMemoryBudgetError::SizeOverflow)?;if next>self.inner.limit{return Err(GpuMemoryBudgetError::CapacityExceeded{requested:bytes,available:self.inner.limit-s.used})}s.used=next;Ok(GpuMemoryReservation{inner:Arc::clone(&self.inner),bytes})}}
#[derive(Debug)]pub struct GpuMemoryReservation{inner:Arc<Inner>,bytes:u64}
impl GpuMemoryReservation{pub fn bytes(&self)->u64{self.bytes}pub fn resize(&mut self,new_bytes:u64)->Result<(),GpuMemoryBudgetError>{let mut s=self.inner.state.lock().map_err(|_|GpuMemoryBudgetError::LockPoisoned)?;let base=s.used.checked_sub(self.bytes).ok_or(GpuMemoryBudgetError::SizeOverflow)?;let next=base.checked_add(new_bytes).ok_or(GpuMemoryBudgetError::SizeOverflow)?;if next>self.inner.limit{return Err(GpuMemoryBudgetError::CapacityExceeded{requested:new_bytes,available:self.inner.limit-base})}s.used=next;self.bytes=new_bytes;Ok(())}}
impl Drop for GpuMemoryReservation{fn drop(&mut self){if let Ok(mut s)=self.inner.state.lock(){if let Some(left)=s.used.checked_sub(self.bytes){s.used=left}}}}
#[cfg(test)]mod tests{use super::*;#[test]fn reserve_and_release(){let b=GpuMemoryBudget::new(100);let r=b.reserve(60).unwrap();assert_eq!(b.used_bytes().unwrap(),60);assert!(matches!(b.reserve(41),Err(GpuMemoryBudgetError::CapacityExceeded{available:40,..})));drop(r);assert_eq!(b.used_bytes().unwrap(),0)}#[test]fn resize_failure_is_atomic(){let b=GpuMemoryBudget::new(100);let mut r=b.reserve(40).unwrap();r.resize(70).unwrap();assert!(r.resize(101).is_err());assert_eq!(r.bytes(),70);assert_eq!(b.used_bytes().unwrap(),70);r.resize(20).unwrap();assert_eq!(b.used_bytes().unwrap(),20)}#[test]fn rejects_overflow(){let b=GpuMemoryBudget::new(u64::MAX);let _r=b.reserve(u64::MAX).unwrap();assert_eq!(b.reserve(1).unwrap_err(),GpuMemoryBudgetError::SizeOverflow)}#[test]fn concurrent_admission_is_bounded(){let b=GpuMemoryBudget::new(100);let ts:Vec<_>=(0..8).map(|_|{let b=b.clone();std::thread::spawn(move||b.reserve(20).ok())}).collect();let held:Vec<_>=ts.into_iter().filter_map(|t|t.join().unwrap()).collect();assert_eq!(held.len(),5);assert_eq!(b.used_bytes().unwrap(),100)}}