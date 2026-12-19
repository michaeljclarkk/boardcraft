use std::cmp::Ordering;

const MAX_COEFFICIENT: u128 = (1 << 96) - 1;
const MAX_SCALE: u32 = 28;
const BASE: u128 = 1_000_000_000_000_000_000;

pub(super) const PRECISION: &str = "The formula result exceeds the supported decimal precision.";

#[derive(Clone, Copy, Debug)]
pub(in crate::store::columns) struct Decimal {
    coefficient: i128,
    scale: u32,
}

impl Decimal {
    pub(in crate::store::columns) const ZERO: Self = Self::integer(0);

    pub(in crate::store::columns) const fn integer(coefficient: i128) -> Self {
        Self {
            coefficient,
            scale: 0,
        }
    }

    pub(in crate::store::columns) fn parse(source: &str) -> Option<Self> {
        let exact = super::super::exact_number(source)?;
        let scale = exact
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len()) as u32;
        let coefficient = exact.replace('.', "").parse().ok()?;
        Some(Self { coefficient, scale })
    }

    pub(super) fn negate(self) -> Self {
        Self {
            coefficient: -self.coefficient,
            ..self
        }
    }

    pub(super) fn round_scale(self) -> Option<u32> {
        let power = 10_i128.pow(self.scale);
        let places = self.coefficient / power;
        if self.coefficient % power == 0 && (0..=i128::from(MAX_SCALE)).contains(&places) {
            Some(places as u32)
        } else {
            None
        }
    }

    pub(super) fn round(self, scale: u32) -> Self {
        if scale >= self.scale {
            return self;
        }
        let divisor = 10_i128.pow(self.scale - scale);
        let quotient = self.coefficient / divisor;
        let remainder = self.coefficient % divisor;
        let coefficient = quotient
            + if remainder.abs() * 2 >= divisor {
                self.coefficient.signum()
            } else {
                0
            };
        Self { coefficient, scale }
    }

    pub(in crate::store::columns) fn add(self, other: Self) -> Result<Self, &'static str> {
        let scale = self.scale.max(other.scale);
        let left = self.aligned(scale);
        let right = other.aligned(scale);
        let left_negative = self.coefficient < 0;
        let right_negative = other.coefficient < 0;
        let (magnitude, negative) = if left_negative == right_negative {
            (left.add(right), left_negative)
        } else if left.cmp(&right) == Ordering::Less {
            (right.subtract(left), right_negative)
        } else {
            (left.subtract(right), left_negative)
        };
        Self::fit(magnitude, scale, negative)
    }

    pub(super) fn multiply(self, other: Self) -> Result<Self, &'static str> {
        let left = self.coefficient.unsigned_abs();
        let right = other.coefficient.unsigned_abs();
        let scale = self.scale + other.scale;
        let small = left.max(right) <= u128::from(u32::MAX);
        // The source drops the scale for products that underflow its small-coefficient
        // path, and for a zero product on the wider multiplication path.
        if (small && scale > 47) || (!small && left.min(right) == 0) {
            return Ok(Self::ZERO);
        }
        Self::fit(
            Wide::multiply(left, right),
            scale,
            (self.coefficient < 0) != (other.coefficient < 0),
        )
    }

    pub(in crate::store::columns) fn divide(self, other: Self) -> Result<Self, &'static str> {
        let divisor = other.coefficient.unsigned_abs();
        if divisor == 0 {
            return Err("Division by zero.");
        }
        let numerator = self.coefficient.unsigned_abs();
        let mut scale = self.scale as i32 - other.scale as i32;
        let mut quotient = numerator / divisor;
        let mut remainder = numerator % divisor;
        let unscale = remainder != 0;
        while scale < 0 || remainder != 0 {
            let expanded = remainder * 10;
            let next = quotient * 10 + expanded / divisor;
            if scale == MAX_SCALE as i32 || next > MAX_COEFFICIENT {
                if scale < 0 {
                    return Err(PRECISION);
                }
                break;
            }
            quotient = next;
            remainder = expanded % divisor;
            scale += 1;
        }
        if remainder * 2 > divisor || (remainder * 2 == divisor && quotient % 2 == 1) {
            if quotient == MAX_COEFFICIENT {
                if scale == 0 {
                    return Err(PRECISION);
                }
                quotient = quotient / 10 + u128::from(quotient % 10 >= 5);
                scale -= 1;
            } else {
                quotient += 1;
            }
        }
        if unscale {
            while scale > 0 && quotient.is_multiple_of(10) {
                quotient /= 10;
                scale -= 1;
            }
        }
        Ok(Self::signed(
            quotient,
            scale as u32,
            (self.coefficient < 0) != (other.coefficient < 0),
        ))
    }

    pub(in crate::store::columns) fn cmp(self, other: Self) -> Ordering {
        let scale = self.scale.max(other.scale);
        match (self.coefficient < 0, other.coefficient < 0) {
            (true, true) => other.aligned(scale).cmp(&self.aligned(scale)),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.aligned(scale).cmp(&other.aligned(scale)),
        }
    }

    fn aligned(self, scale: u32) -> Wide {
        let mut value = Wide::from(self.coefficient.unsigned_abs());
        for _ in self.scale..scale {
            value.shift_decimal();
        }
        value
    }

    fn fit(mut magnitude: Wide, mut scale: u32, negative: bool) -> Result<Self, &'static str> {
        let mut last = 0;
        let mut sticky = false;
        loop {
            if scale <= MAX_SCALE
                && let Some(coefficient) = magnitude.coefficient()
            {
                let up = last > 5 || (last == 5 && (sticky || coefficient % 2 == 1));
                if coefficient + u128::from(up) <= MAX_COEFFICIENT {
                    return Ok(Self::signed(coefficient + u128::from(up), scale, negative));
                }
            }
            if scale == 0 {
                return Err(PRECISION);
            }
            sticky |= last != 0;
            last = magnitude.truncate_decimal();
            scale -= 1;
        }
    }

    fn signed(magnitude: u128, scale: u32, negative: bool) -> Self {
        let coefficient = magnitude as i128;
        Self {
            coefficient: if negative { -coefficient } else { coefficient },
            scale,
        }
    }
}

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.coefficient < 0 {
            write!(f, "-")?;
        }
        let magnitude = self.coefficient.unsigned_abs();
        if self.scale == 0 {
            return write!(f, "{magnitude}");
        }
        let divisor = 10_u128.pow(self.scale);
        let width = self.scale as usize;
        write!(f, "{}.{:0width$}", magnitude / divisor, magnitude % divisor)
    }
}

// A pair of 96-bit coefficients needs up to 58 decimal digits before rounding.
#[derive(Clone, Copy)]
struct Wide([u64; 4]);

impl From<u128> for Wide {
    fn from(value: u128) -> Self {
        Self([(value % BASE) as u64, (value / BASE) as u64, 0, 0])
    }
}

impl Wide {
    fn coefficient(self) -> Option<u128> {
        if self.0[2] != 0 || self.0[3] != 0 {
            return None;
        }
        let value = u128::from(self.0[1]) * BASE + u128::from(self.0[0]);
        (value <= MAX_COEFFICIENT).then_some(value)
    }

    fn cmp(&self, other: &Self) -> Ordering {
        self.0.iter().rev().cmp(other.0.iter().rev())
    }

    fn add(mut self, other: Self) -> Self {
        let mut carry = 0;
        for (digit, other) in self.0.iter_mut().zip(other.0) {
            let value = u128::from(*digit) + u128::from(other) + carry;
            *digit = (value % BASE) as u64;
            carry = value / BASE;
        }
        Self(self.0)
    }

    fn subtract(mut self, other: Self) -> Self {
        let mut borrow = 0;
        for (digit, other) in self.0.iter_mut().zip(other.0) {
            let difference = i128::from(*digit) - i128::from(other) - borrow;
            borrow = i128::from(difference < 0);
            *digit = (difference + borrow * BASE as i128) as u64;
        }
        Self(self.0)
    }

    fn multiply(left: u128, right: u128) -> Self {
        let mut product = [0; 4];
        let left = [left % BASE, left / BASE];
        let right = [right % BASE, right / BASE];
        for (i, left) in left.into_iter().enumerate() {
            let mut carry = 0;
            for (j, right) in right.into_iter().enumerate() {
                let value = u128::from(product[i + j]) + left * right + carry;
                product[i + j] = (value % BASE) as u64;
                carry = value / BASE;
            }
            product[i + 2] = carry as u64;
        }
        Self(product)
    }

    fn shift_decimal(&mut self) {
        let mut carry = 0;
        for digit in &mut self.0 {
            let value = u128::from(*digit) * 10 + carry;
            *digit = (value % BASE) as u64;
            carry = value / BASE;
        }
    }

    fn truncate_decimal(&mut self) -> u128 {
        let mut remainder = 0;
        for digit in self.0.iter_mut().rev() {
            let value = remainder * BASE + u128::from(*digit);
            *digit = (value / 10) as u64;
            remainder = value % 10;
        }
        remainder
    }
}
