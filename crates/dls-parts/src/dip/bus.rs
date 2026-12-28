//! Package pinouts of the chips with buses: the processors and their
//! support chips. Each package pin is a bit of one of the part's pins
//! (`d3` is bit 3 of `d`) or a whole 1-bit pin (`ca1`); see
//! [`crate::library::package_pin`]. The parts are simulated whole, so
//! these definitions only draw and wire the package.

use super::{DipDef, Pins};

fn none(_: &mut Pins) {}

pub static MOS6502: DipDef = DipDef {
    name: "6502",
    description: "NMOS 6502 CPU",
    pinout: "VSS rdy -phi1 irq_n NC nmi_n >sync VCC >addr0 >addr1 >addr2 >addr3 >addr4 >addr5 >addr6 >addr7 >addr8 >addr9 >addr10 >addr11 VSS >addr12 >addr13 >addr14 >addr15 =data7 =data6 =data5 =data4 =data3 =data2 =data1 =data0 >rw NC NC clk -so -phi2 reset_n",
    delay_ns: 0,
    eval: none,
};

pub static CDP1802: DipDef = DipDef {
    name: "1802",
    description: "RCA CDP1802 COSMAC CPU",
    pinout: "clk wait_n clear_n >q >sc1 >sc0 >mrd_n =bus7 =bus6 =bus5 =bus4 =bus3 =bus2 =bus1 =bus0 VCC >n2 >n1 >n0 VSS ef_n3 ef_n2 ef_n1 ef_n0 >ma0 >ma1 >ma2 >ma3 >ma4 >ma5 >ma6 >ma7 >tpb >tpa >mwr_n int_n dma_out_n dma_in_n -xtal VDD",
    delay_ns: 0,
    eval: none,
};

pub static CDP1861: DipDef = DipDef {
    name: "1861",
    description: "RCA CDP1861 Pixie video display controller",
    pinout: "clk %dmao_n %int_n tpa tpb >comp_sync_n >video reset_n >efx_n disp_on disp_off VSS di0 di1 di2 di3 di4 di5 di6 di7 sc0 sc1 >clear_n VDD",
    delay_ns: 0,
    eval: none,
};

pub static I8008: DipDef = DipDef {
    name: "i8008",
    description: "Intel 8008 8-bit CPU",
    pinout: "VDD =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 VCC >s2 >s1 >s0 >sync phi2 phi1 ready interrupt",
    delay_ns: 0,
    eval: none,
};

pub static I8080: DipDef = DipDef {
    name: "i8080",
    description: "Intel 8080 8-bit CPU",
    pinout: "}a10 GND =d4 =d5 =d6 =d7 =d3 =d2 =d1 =d0 -vbb reset hold int phi2 >inte >dbin >wr_n >sync VCC >hlda phi1 ready >wait }a0 }a1 }a2 VDD }a3 }a4 }a5 }a6 }a7 }a8 }a9 }a15 }a12 }a13 }a14 }a11",
    delay_ns: 0,
    eval: none,
};

pub static Z80: DipDef = DipDef {
    name: "z80",
    description: "Zilog Z80 8-bit CPU",
    pinout: "}a11 }a12 }a13 }a14 }a15 clk =d4 =d3 =d5 =d6 VCC =d2 =d7 =d0 =d1 int_n nmi_n >halt_n }mreq_n }iorq_n }rd_n }wr_n >busak_n wait_n busrq_n reset_n >m1_n >rfsh_n GND }a0 }a1 }a2 }a3 }a4 }a5 }a6 }a7 }a8 }a9 }a10",
    delay_ns: 0,
    eval: none,
};

pub static I4004: DipDef = DipDef {
    name: "i4004",
    description: "Intel 4004 4-bit CPU",
    pinout: "=d0 =d1 =d2 =d3 VSS phi1 phi2 >sync reset test >cm_rom VDD >cm_ram3 >cm_ram2 >cm_ram1 >cm_ram0",
    delay_ns: 0,
    eval: none,
};

pub static I4001: DipDef = DipDef {
    name: "i4001",
    description: "Intel 4001 256 x 8 ROM with a 4-line I/O port",
    pinout: "=d0 =d1 =d2 =d3 VSS phi1 phi2 sync reset cl cm VDD =io3 =io2 =io1 =io0",
    delay_ns: 0,
    eval: none,
};

pub static I4002: DipDef = DipDef {
    name: "i4002",
    description: "Intel 4002 320-bit RAM with a 4-line output port",
    pinout: "=d0 =d1 =d2 =d3 VSS phi1 phi2 sync reset p0 cm VDD >o3 >o2 >o1 >o0",
    delay_ns: 0,
    eval: none,
};

pub static I4003: DipDef = DipDef {
    name: "i4003",
    description: "Intel 4003 10-bit shift register",
    pinout: "cp data_in >q0 >q1 VSS >q2 >q3 >q4 >q5 >q6 >q7 >q8 >q9 VDD >serial_out e",
    delay_ns: 0,
    eval: none,
};

pub static AM2901: DipDef = DipDef {
    name: "am2901",
    description: "Am2901 4-bit microprocessor slice",
    pinout: "a3 a2 a1 a0 i6 i8 i7 =ram3 =ram0 VCC %f_zero i0 i1 i2 cp =q3 b0 b1 b2 b3 =q0 d3 d2 d1 d0 i3 i5 i4 cn GND >f3 >g_n >cn4 >ovr >p_n }y0 }y1 }y2 }y3 oe_n",
    delay_ns: 0,
    eval: none,
};

pub static AM2903: DipDef = DipDef {
    name: "am2903",
    description: "Am2903 4-bit microprocessor slice",
    pinout: "=qio0 ea_n da0 da1 da2 da3 i2 i3 i4 cn >cn4 >p_n GND >g_n oey_n =y0 =y1 =y2 =y3 =sio0 =sio3 =z =db0 =db1 =db2 =db3 a3 a2 a1 a0 oeb_n i8 i7 i6 i5 VCC we_n ien_n lss_n =write_n i1 i0 cp b0 b1 b2 b3 =qio3",
    delay_ns: 0,
    eval: none,
};

pub static AM2904: DipDef = DipDef {
    name: "am2904",
    description: "Am2904 status and shift control unit",
    pinout: "i7 ceu_n i6 i5 i4 i3 cem_n ez_n iz VCC ec_n ic en_n in eovr_n iovr cp i0 i1 oey_n i2 i11 i12 cx >c0 oect_n }ct =y3 =y2 GND =y1 =y0 =qion =qio0 =sion =sio0 se_n i10 i9 i8",
    delay_ns: 0,
    eval: none,
};

pub static AM2909: DipDef = DipDef {
    name: "am2909",
    description: "Am2909 4-bit microprogram sequencer",
    pinout: "re_n r3 r2 r1 r0 or3 d3 or2 d2 or1 d1 or0 d0 GND zero_n s0 s1 }y0 }y1 }y2 }y3 oe_n cn >cn4 fe_n pup cp VCC",
    delay_ns: 0,
    eval: none,
};

pub static AM2910: DipDef = DipDef {
    name: "am2910",
    description: "Am2910 12-bit microprogram controller",
    pinout: "}y4 d4 }y5 d5 >vect_n >pl_n >map_n i3 i2 VCC i1 i0 ccen_n cc_n rld_n >full_n d6 }y6 d7 }y7 d8 }y8 d9 }y9 d10 }y10 d11 }y11 oe_n GND cp ci }y0 d0 }y1 d1 }y2 d2 }y3 d3",
    delay_ns: 0,
    eval: none,
};

pub static AM2914: DipDef = DipDef {
    name: "am2914",
    description: "Am2914 vectored priority interrupt controller",
    pinout: "p_n3 =m3 >gs_n gar_n ge_n id_n >rd_n >pd %ir_n VCC =s2 =s1 =s0 >so_n >gas_n }v2 }v1 }v0 =m7 p_n7 =m6 p_n6 =m5 p_n5 =m4 p_n4 lb i0 cp GND i1 i2 i3 ie_n p_n0 =m0 p_n1 =m1 p_n2 =m2",
    delay_ns: 0,
    eval: none,
};

pub static AM2911: DipDef = DipDef {
    name: "am2911",
    description: "Am2911 4-bit microprogram sequencer",
    pinout: "cp VCC re_n d3 d2 d1 d0 GND zero_n s0 s1 }y0 }y1 }y2 }y3 oe_n cn >cn4 fe_n pup",
    delay_ns: 0,
    eval: none,
};

pub static AM29705: DipDef = DipDef {
    name: "am29705",
    description: "Am29705 16 x 4-bit two-port register file",
    pinout: "d1 d0 we1_n b0 b1 b2 b3 alo_n le }yb0 }ya0 }yb1 }ya1 GND }yb2 }ya2 }yb3 }ya3 oeb_n oea_n a3 a2 a1 a0 we2_n d3 d2 VCC",
    delay_ns: 0,
    eval: none,
};

pub static W65C02: DipDef = DipDef {
    name: "65C02",
    description: "WDC W65C02S CPU",
    pinout: "-vpb_n rdy -phi1o irq_n -mlb_n nmi_n >sync VDD >addr0 >addr1 >addr2 >addr3 >addr4 >addr5 >addr6 >addr7 >addr8 >addr9 >addr10 >addr11 VSS >addr12 >addr13 >addr14 >addr15 =data7 =data6 =data5 =data4 =data3 =data2 =data1 =data0 >rw NC -be clk -so_n -phi2o reset_n",
    delay_ns: 0,
    eval: none,
};

/// The JEDEC 28-pin package of 32K by 8 memories.
const MEMORY_32K: &str = "a14 a12 a7 a6 a5 a4 a3 a2 a1 a0 =d0 =d1 =d2 GND =d3 =d4 =d5 =d6 =d7 ce_n a10 oe_n a11 a9 a8 a13 we_n VCC";

pub static SRAM62256: DipDef =
    DipDef { name: "62256", description: "62256 static RAM", pinout: MEMORY_32K, delay_ns: 0, eval: none };

pub static EEPROM28C256: DipDef =
    DipDef { name: "28C256", description: "28C256 EEPROM", pinout: MEMORY_32K, delay_ns: 0, eval: none };

pub static EEPROM24C: DipDef = DipDef {
    name: "24C",
    description: "24C serial EEPROM",
    pinout: "a0 a1 a2 GND =sda scl wp VCC",
    delay_ns: 0,
    eval: none,
};

pub static DS1307: DipDef = DipDef {
    name: "DS1307",
    description: "DS1307 clock and calendar",
    pinout: "-x1 -x2 -vbat GND =sda scl %sqw VCC",
    delay_ns: 0,
    eval: none,
};

pub static MAX7219: DipDef = DipDef {
    name: "MAX7219",
    description: "MAX7219 LED display driver",
    pinout: "din >dig0 >dig4 GND >dig6 >dig2 >dig3 >dig7 GND >dig5 >dig1 load clk >a >f >b >g -iset VCC >c >e >dp >d >dout",
    delay_ns: 0,
    eval: none,
};

pub static TMS9918A: DipDef = DipDef {
    name: "TMS9918A",
    description: "TMS9918A video display processor",
    pinout: "-ras_n -cas_n -ad7 -ad6 -ad5 -ad4 -ad3 -ad2 -ad1 -ad0 -rw GND mode csw_n csr_n %int_n =d0 =d1 =d2 =d3 =d4 =d5 =d6 =d7 -rd7 -rd6 -rd5 -rd4 -rd3 -rd2 -rd1 -rd0 VCC reset_n -extvdp -comvid -gromclk -cpuclk -xtal1 -xtal2",
    delay_ns: 0,
    eval: none,
};

pub static TMS9929A: DipDef = DipDef {
    name: "TMS9929A",
    description: "TMS9929A video display processor",
    pinout: "-ras_n -cas_n -ad7 -ad6 -ad5 -ad4 -ad3 -ad2 -ad1 -ad0 -rw GND mode csw_n csr_n %int_n =d0 =d1 =d2 =d3 =d4 =d5 =d6 =d7 -rd7 -rd6 -rd5 -rd4 -rd3 -rd2 -rd1 -rd0 VCC reset_n -b_y -y -gromclk -r_y -xtal1 -xtal2",
    delay_ns: 0,
    eval: none,
};

pub static PIA: DipDef = DipDef {
    name: "6821",
    description: "6520 / 6821 PIA",
    pinout: "VSS =pa0 =pa1 =pa2 =pa3 =pa4 =pa5 =pa6 =pa7 =pb0 =pb1 =pb2 =pb3 =pb4 =pb5 =pb6 =pb7 cb1 =cb2 VCC rw cs0 cs2_n cs1 e =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 res_n rs1 rs0 %irqb_n %irqa_n =ca2 ca1",
    delay_ns: 0,
    eval: none,
};

pub static VIA: DipDef = DipDef {
    name: "6522",
    description: "6522 VIA",
    pinout: "VSS =pa0 =pa1 =pa2 =pa3 =pa4 =pa5 =pa6 =pa7 =pb0 =pb1 =pb2 =pb3 =pb4 =pb5 =pb6 =pb7 =cb1 =cb2 VCC %irq_n rw cs2_n cs1 phi2 =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 res_n rs3 rs2 rs1 rs0 =ca2 ca1",
    delay_ns: 0,
    eval: none,
};

pub static RIOT: DipDef = DipDef {
    name: "6532",
    description: "6532 RIOT",
    pinout: "VSS a5 a4 a3 a2 a1 a0 =pa0 =pa1 =pa2 =pa3 =pa4 =pa5 =pa6 =pa7 =pb7 =pb6 =pb5 =pb4 VDD =pb3 =pb2 =pb1 =pb0 %irq_n =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 res_n rw rs_n cs2_n cs1 phi2 a6",
    delay_ns: 0,
    eval: none,
};

pub static PPI8255: DipDef = DipDef {
    name: "8255",
    description: "8255 programmable peripheral interface",
    pinout: "=pa3 =pa2 =pa1 =pa0 rd_n cs_n GND a1 a0 =pc7 =pc6 =pc5 =pc4 =pc0 =pc1 =pc2 =pc3 =pb0 =pb1 =pb2 =pb3 =pb4 =pb5 =pb6 =pb7 VCC =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 reset wr_n =pa7 =pa6 =pa5 =pa4",
    delay_ns: 0,
    eval: none,
};

pub static PIT8253: DipDef = DipDef {
    name: "8253",
    description: "8253 / 8254 programmable interval timer",
    pinout: "=d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 clk0 >out0 gate0 GND >out1 gate1 clk1 gate2 >out2 clk2 a0 a1 cs_n rd_n wr_n VCC",
    delay_ns: 0,
    eval: none,
};

pub static Z80CTC: DipDef = DipDef {
    name: "Z80CTC",
    description: "Z80 CTC",
    pinout: "=d4 =d5 =d6 =d7 GND rd_n >zc0 >zc1 >zc2 iorq_n >ieo %int_n iei m1_n clk ce_n reset_n cs0 cs1 trg3 trg2 trg1 trg0 VCC =d0 =d1 =d2 =d3",
    delay_ns: 0,
    eval: none,
};

pub static Z80PIO: DipDef = DipDef {
    name: "Z80PIO",
    description: "Z80 PIO",
    pinout: "=d2 =d7 =d6 ce_n cd ba =pa7 =pa6 =pa5 =pa4 GND =pa3 =pa2 =pa1 =pa0 astb_n bstb_n >ardy =d0 =d1 >brdy >ieo %int_n iei clk VCC =pb0 =pb1 =pb2 =pb3 =pb4 =pb5 =pb6 =pb7 rd_n iorq_n m1_n =d5 =d4 =d3",
    delay_ns: 0,
    eval: none,
};

pub static ACIA6551: DipDef = DipDef {
    name: "6551",
    description: "6551 ACIA",
    pinout: "VSS cs0 cs1_n -res_n -rxc -xtal1 -xtal2 >rts_n cts_n >txd >dtr_n rxd rs0 rs1 VDD dcd_n dsr_n =d0 =d1 =d2 =d3 =d4 =d5 =d6 =d7 %irq_n phi2 rw",
    delay_ns: 0,
    eval: none,
};

pub static ACIA6850: DipDef = DipDef {
    name: "6850",
    description: "6850 ACIA",
    pinout: "VSS rxd -rxclk -txclk >rts_n >txd %irq_n cs0 cs2_n cs1 rs VCC rw e =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 dcd_n cts_n",
    delay_ns: 0,
    eval: none,
};

pub static CRTC: DipDef = DipDef {
    name: "6845",
    description: "6845 / 6545 CRTC",
    pinout: "VSS res_n -lpstb >ma0 >ma1 >ma2 >ma3 >ma4 >ma5 >ma6 >ma7 >ma8 >ma9 >ma10 >ma11 >ma12 >ma13 >de >cursor VCC clk rw e rs cs_n =d7 =d6 =d5 =d4 =d3 =d2 =d1 =d0 >ra4 >ra3 >ra2 >ra1 >ra0 >hsync >vsync",
    delay_ns: 0,
    eval: none,
};
