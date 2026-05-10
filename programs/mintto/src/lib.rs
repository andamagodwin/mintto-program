use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, Transfer};

declare_id!("Do3A61V3ZiKfWnLpYM8FResQCDFNQ4hsHgPZxMXMtduf");

#[program]
pub mod mintto {
    use super::*;

    pub fn create_group(
        ctx: Context<CreateGroup>,
        group_name: String,
        weekly_amount: u64,
        total_weeks: u8,
    ) -> Result<()> {
        require!(group_name.len() <= 32, MinttoError::NameTooLong);
        require!(weekly_amount > 0, MinttoError::InvalidAmount);
        require!(total_weeks > 0 && total_weeks <= 52, MinttoError::InvalidWeeks);

        let group = &mut ctx.accounts.group;
        group.creator = ctx.accounts.creator.key();
        group.name = group_name;
        group.weekly_amount = weekly_amount;
        group.total_weeks = total_weeks;
        group.current_week = 0;
        group.total_deposited = 0;
        group.member_count = 1;
        group.vault = ctx.accounts.vault.key();
        group.token_mint = ctx.accounts.token_mint.key();
        group.created_at = Clock::get()?.unix_timestamp;
        group.bump = ctx.bumps.group;
        group.vault_bump = ctx.bumps.vault;

        let members = &mut ctx.accounts.members;
        members.group = group.key();
        members.addresses = vec![ctx.accounts.creator.key()];
        members.deposits = vec![0];
        members.bump = ctx.bumps.members;

        Ok(())
    }

    pub fn join_group(ctx: Context<JoinGroup>) -> Result<()> {
        let group = &mut ctx.accounts.group;
        let members = &mut ctx.accounts.members;

        require!(group.member_count < 10, MinttoError::GroupFull);
        require!(
            !members.addresses.contains(&ctx.accounts.member.key()),
            MinttoError::AlreadyMember
        );

        members.addresses.push(ctx.accounts.member.key());
        members.deposits.push(0);
        group.member_count += 1;

        Ok(())
    }

    pub fn deposit(ctx: Context<Deposit>, amount: u64) -> Result<()> {
        let group = &mut ctx.accounts.group;
        let members = &mut ctx.accounts.members;

        require!(amount > 0, MinttoError::InvalidAmount);

        let member_index = members
            .addresses
            .iter()
            .position(|addr| addr == &ctx.accounts.depositor.key())
            .ok_or(MinttoError::NotAMember)?;

        let transfer_ctx = CpiContext::new(
            ctx.accounts.token_program.to_account_info(),
            Transfer {
                from: ctx.accounts.depositor_token_account.to_account_info(),
                to: ctx.accounts.vault.to_account_info(),
                authority: ctx.accounts.depositor.to_account_info(),
            },
        );
        token::transfer(transfer_ctx, amount)?;

        members.deposits[member_index] += amount;
        group.total_deposited += amount;

        let expected_per_week = group.weekly_amount;
        let total_member_deposits = members.deposits[member_index];
        let weeks_covered = total_member_deposits / expected_per_week;
        if weeks_covered > group.current_week as u64 {
            group.current_week = weeks_covered.min(group.total_weeks as u64) as u8;
        }

        emit!(DepositEvent {
            group: group.key(),
            depositor: ctx.accounts.depositor.key(),
            amount,
            total_deposited: group.total_deposited,
            week: group.current_week,
        });

        Ok(())
    }

    pub fn withdraw(ctx: Context<Withdraw>, amount: u64) -> Result<()> {
        let group = &ctx.accounts.group;
        let members = &ctx.accounts.members;

        require!(
            ctx.accounts.withdrawer.key() == group.creator,
            MinttoError::NotCreator
        );
        require!(
            group.current_week >= group.total_weeks,
            MinttoError::SavingsNotComplete
        );
        require!(amount > 0, MinttoError::InvalidAmount);
        require!(
            members.addresses.contains(&ctx.accounts.withdrawer.key()),
            MinttoError::NotAMember
        );

        let group_key = group.creator.key();
        let seeds = &[
            b"vault",
            group_key.as_ref(),
            &[group.vault_bump],
        ];
        let signer_seeds = &[&seeds[..]];

        let transfer_ctx = CpiContext::new_with_signer(
            ctx.accounts.token_program.to_account_info(),
            Transfer {
                from: ctx.accounts.vault.to_account_info(),
                to: ctx.accounts.withdrawer_token_account.to_account_info(),
                authority: ctx.accounts.vault.to_account_info(),
            },
            signer_seeds,
        );
        token::transfer(transfer_ctx, amount)?;

        emit!(WithdrawEvent {
            group: group.key(),
            withdrawer: ctx.accounts.withdrawer.key(),
            amount,
        });

        Ok(())
    }
}

#[derive(Accounts)]
#[instruction(group_name: String)]
pub struct CreateGroup<'info> {
    #[account(mut)]
    pub creator: Signer<'info>,

    #[account(
        init,
        payer = creator,
        space = 8 + Group::INIT_SPACE,
        seeds = [b"group", creator.key().as_ref(), group_name.as_bytes()],
        bump
    )]
    pub group: Account<'info, Group>,

    #[account(
        init,
        payer = creator,
        token::mint = token_mint,
        token::authority = vault,
        seeds = [b"vault", creator.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, TokenAccount>,

    #[account(
        init,
        payer = creator,
        space = 8 + Members::INIT_SPACE,
        seeds = [b"members", group.key().as_ref()],
        bump
    )]
    pub members: Account<'info, Members>,

    pub token_mint: Account<'info, Mint>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
    pub rent: Sysvar<'info, Rent>,
}

#[derive(Accounts)]
pub struct JoinGroup<'info> {
    #[account(mut)]
    pub member: Signer<'info>,

    #[account(mut)]
    pub group: Account<'info, Group>,

    #[account(
        mut,
        seeds = [b"members", group.key().as_ref()],
        bump = members.bump
    )]
    pub members: Account<'info, Members>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub depositor: Signer<'info>,

    #[account(mut)]
    pub group: Account<'info, Group>,

    #[account(
        mut,
        seeds = [b"members", group.key().as_ref()],
        bump = members.bump
    )]
    pub members: Account<'info, Members>,

    #[account(
        mut,
        constraint = vault.key() == group.vault
    )]
    pub vault: Account<'info, TokenAccount>,

    #[account(
        mut,
        constraint = depositor_token_account.owner == depositor.key(),
        constraint = depositor_token_account.mint == group.token_mint
    )]
    pub depositor_token_account: Account<'info, TokenAccount>,

    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub withdrawer: Signer<'info>,

    #[account(mut)]
    pub group: Account<'info, Group>,

    #[account(
        seeds = [b"members", group.key().as_ref()],
        bump = members.bump
    )]
    pub members: Account<'info, Members>,

    #[account(
        mut,
        constraint = vault.key() == group.vault
    )]
    pub vault: Account<'info, TokenAccount>,

    #[account(
        mut,
        constraint = withdrawer_token_account.owner == withdrawer.key(),
        constraint = withdrawer_token_account.mint == group.token_mint
    )]
    pub withdrawer_token_account: Account<'info, TokenAccount>,

    pub token_program: Program<'info, Token>,
}

#[account]
#[derive(InitSpace)]
pub struct Group {
    pub creator: Pubkey,
    #[max_len(32)]
    pub name: String,
    pub weekly_amount: u64,
    pub total_weeks: u8,
    pub current_week: u8,
    pub total_deposited: u64,
    pub member_count: u8,
    pub vault: Pubkey,
    pub token_mint: Pubkey,
    pub created_at: i64,
    pub bump: u8,
    pub vault_bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct Members {
    pub group: Pubkey,
    #[max_len(10)]
    pub addresses: Vec<Pubkey>,
    #[max_len(10)]
    pub deposits: Vec<u64>,
    pub bump: u8,
}

#[event]
pub struct DepositEvent {
    pub group: Pubkey,
    pub depositor: Pubkey,
    pub amount: u64,
    pub total_deposited: u64,
    pub week: u8,
}

#[event]
pub struct WithdrawEvent {
    pub group: Pubkey,
    pub withdrawer: Pubkey,
    pub amount: u64,
}

#[error_code]
pub enum MinttoError {
    #[msg("Group name must be 32 characters or less")]
    NameTooLong,
    #[msg("Amount must be greater than zero")]
    InvalidAmount,
    #[msg("Weeks must be between 1 and 52")]
    InvalidWeeks,
    #[msg("Group is full (max 10 members)")]
    GroupFull,
    #[msg("Already a member of this group")]
    AlreadyMember,
    #[msg("Not a member of this group")]
    NotAMember,
    #[msg("Only the group creator can withdraw")]
    NotCreator,
    #[msg("Savings period not yet complete")]
    SavingsNotComplete,
}
