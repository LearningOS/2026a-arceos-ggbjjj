#![cfg_attr(feature = "axstd", no_std)]
#![cfg_attr(feature = "axstd", no_main)]
#![feature(asm_const)]
#![feature(riscv_ext_intrinsics)]

extern crate alloc;
#[cfg(feature = "axstd")]
extern crate axstd as std;
#[macro_use]
extern crate axlog;

mod task;
mod vcpu;
mod regs;
mod csrs;
mod sbi;
mod loader;

use crate::regs::GprIndex::{self, A0, A1};
use axhal::mem::PAGE_SIZE_4K;
use axmm::AddrSpace;
use csrs::defs::hstatus;
use csrs::{RiscvCsrTrait, CSR};
use loader::load_vm_image;
use riscv::register::{scause, sstatus, stval};
use sbi::SbiMessage;
use tock_registers::LocalRegisterCopy;
use vcpu::{_run_guest, VmCpuRegisters};

const VM_ENTRY: usize = 0x8020_0000;
const GUEST_HART_ID: usize = 0x1234;
const GUEST_DEVICE_ADDRESS: usize = 0x40;
const GUEST_DEVICE_VALUE: usize = 0x6688;

const RD_SHIFT: u32 = 7;
const RD_MASK: u32 = 0x1f << RD_SHIFT;
const READ_MHARTID: u32 = 0xf140_2073; // csrr rd, mhartid with rd cleared
const LOAD_DEVICE: u32 = (GUEST_DEVICE_ADDRESS as u32) << 20 | 0x3003; // ld rd, 64(zero)

#[cfg_attr(feature = "axstd", no_mangle)]
fn main() {
    ax_println!("Hypervisor ...");

    // A new address space for vm.
    let mut uspace = axmm::new_user_aspace().unwrap();

    // Load vm binary file into address space.
    if let Err(e) = load_vm_image("/sbin/skernel2", &mut uspace) {
        panic!("Cannot load app! {:?}", e);
    }

    // Setup context to prepare to enter guest mode.
    let mut ctx = VmCpuRegisters::default();
    prepare_guest_context(&mut ctx);

    // Setup pagetable for 2nd address mapping.
    let hgatp = 8usize << 60 | usize::from(uspace.page_table_root()) >> 12;
    set_guest_page_table(hgatp);

    loop {
        unsafe { _run_guest(&mut ctx) };
        if vmexit_handler(&mut ctx, &uspace) {
            break;
        }
    }

    set_guest_page_table(0);
    ax_println!("Shutdown vm normally!");
}

fn set_guest_page_table(hgatp: usize) {
    unsafe {
        core::arch::asm!(
            "csrw hgatp, {hgatp}",
            hgatp = in(reg) hgatp,
        );
        core::arch::riscv64::hfence_gvma_all();
    }
}

fn vmexit_handler(ctx: &mut VmCpuRegisters, uspace: &AddrSpace) -> bool {
    use scause::{Exception, Trap};

    let cause = scause::read().cause();
    let trap_value = stval::read();
    let (expected_instruction, value) = match cause {
        Trap::Exception(Exception::VirtualSupervisorEnvCall) => {
            let gprs = &ctx.guest_regs.gprs;
            let sbi_msg = SbiMessage::from_regs(gprs.a_regs());
            ax_println!("VmExit Reason: VSuperEcall: {:?}", sbi_msg);
            assert!(matches!(sbi_msg, Ok(SbiMessage::Reset(_))));
            let a0 = gprs.reg(A0);
            let a1 = gprs.reg(A1);
            ax_println!("a0 = {:#x}, a1 = {:#x}", a0, a1);
            assert_eq!(a0, GUEST_DEVICE_VALUE);
            assert_eq!(a1, GUEST_HART_ID);
            return true;
        }
        Trap::Exception(Exception::IllegalInstruction) => (READ_MHARTID, GUEST_HART_ID),
        Trap::Exception(Exception::LoadGuestPageFault) if trap_value == GUEST_DEVICE_ADDRESS => {
            (LOAD_DEVICE, GUEST_DEVICE_VALUE)
        }
        _ => {
            panic!(
                "Unhandled trap: {:?}, sepc: {:#x}, stval: {:#x}",
                cause, ctx.guest_regs.sepc, trap_value
            );
        }
    };

    let pc = ctx.guest_regs.sepc;
    let mut bytes = [0; 4];
    assert!((VM_ENTRY..=VM_ENTRY + PAGE_SIZE_4K - bytes.len()).contains(&pc));
    uspace
        .read(pc.into(), &mut bytes)
        .expect("read guest instruction");
    let instruction = u32::from_le_bytes(bytes);
    assert_eq!(
        instruction & !RD_MASK,
        expected_instruction,
        "unsupported guest instruction"
    );
    let rd = GprIndex::from_raw((instruction & RD_MASK) >> RD_SHIFT).unwrap();
    ctx.guest_regs.gprs.set_reg(rd, value);
    ctx.guest_regs.sepc += bytes.len();
    false
}

fn prepare_guest_context(ctx: &mut VmCpuRegisters) {
    // Set hstatus
    let mut hstatus =
        LocalRegisterCopy::<usize, hstatus::Register>::new(riscv::register::hstatus::read().bits());
    // Set Guest bit in order to return to guest mode.
    hstatus.modify(hstatus::spv::Guest);
    // Set SPVP bit in order to accessing VS-mode memory from HS-mode.
    hstatus.modify(hstatus::spvp::Supervisor);
    CSR.hstatus.write_value(hstatus.get());
    ctx.guest_regs.hstatus = hstatus.get();

    // Set sstatus in guest mode.
    let mut sstatus = sstatus::read();
    sstatus.set_spp(sstatus::SPP::Supervisor);
    ctx.guest_regs.sstatus = sstatus.bits();
    // Return to entry to start vm.
    ctx.guest_regs.sepc = VM_ENTRY;
}
