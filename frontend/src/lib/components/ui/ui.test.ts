import { describe, it, expect, vi } from 'vitest';
import { render, fireEvent, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import Switch from './Switch.svelte';
import Dialog from './Dialog.svelte';
import Button from './Button.svelte';
import Badge from './Badge.svelte';
import Tooltip from './Tooltip.svelte';
import Input from './Input.svelte';

function textSnippet(text: string) {
  return createRawSnippet(() => ({
    render: () => `<span>${text}</span>`
  }));
}

describe('Switch', () => {
  it('Switch toggles via click and ignores clicks when busy/disabled', async () => {
    const onCheckedChange = vi.fn();
    const { getByRole, rerender } = render(Switch, {
      checked: false,
      ariaLabel: 'Toggle mod',
      onCheckedChange
    });

    const toggle = getByRole('switch', { name: 'Toggle mod' });
    expect(toggle).toHaveAttribute('aria-checked', 'false');

    await fireEvent.click(toggle);
    expect(onCheckedChange).toHaveBeenCalledTimes(1);
    expect(onCheckedChange).toHaveBeenCalledWith(true);

    await rerender({
      checked: true,
      busy: true,
      ariaLabel: 'Toggle mod',
      onCheckedChange
    });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAttribute('aria-busy', 'true');
    await fireEvent.click(toggle);
    expect(onCheckedChange).toHaveBeenCalledTimes(1);

    await rerender({
      checked: true,
      busy: false,
      disabled: true,
      ariaLabel: 'Toggle mod',
      onCheckedChange
    });
    expect(toggle).toBeDisabled();
    await fireEvent.click(toggle);
    expect(onCheckedChange).toHaveBeenCalledTimes(1);
  });
});

describe('Dialog', () => {
  it('Dialog renders title/content when open and closes on Escape', async () => {
    const onOpenChange = vi.fn();
    const { queryByRole, getByRole, getByText, rerender } = render(Dialog, {
      open: false,
      title: 'Confirm uninstall',
      description: 'Restores original files.',
      onOpenChange,
      children: textSnippet('Game files will be removed.'),
      footer: textSnippet('Cancel')
    });

    expect(queryByRole('dialog')).not.toBeInTheDocument();

    await rerender({
      open: true,
      title: 'Confirm uninstall',
      description: 'Restores original files.',
      onOpenChange,
      children: textSnippet('Game files will be removed.'),
      footer: textSnippet('Cancel')
    });

    const dialog = await waitFor(() => getByRole('dialog'));
    expect(dialog).toBeInTheDocument();
    expect(getByText('Confirm uninstall')).toBeInTheDocument();
    expect(getByText('Restores original files.')).toBeInTheDocument();
    expect(getByText('Game files will be removed.')).toBeInTheDocument();
    expect(getByText('Cancel')).toBeInTheDocument();

    await fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => {
      expect(onOpenChange).toHaveBeenCalledWith(false);
    });
  });
});

describe('Button', () => {
  it('Button applies primary/danger variants and forwards onclick', async () => {
    const onclick = vi.fn();
    const { getByRole, rerender } = render(Button, {
      variant: 'primary',
      size: 'sm',
      onclick,
      children: textSnippet('Install')
    });

    const btn = getByRole('button', { name: 'Install' });
    expect(btn).toHaveAttribute('data-variant', 'primary');
    expect(btn).toHaveAttribute('data-size', 'sm');

    await fireEvent.click(btn);
    expect(onclick).toHaveBeenCalledTimes(1);

    await rerender({
      variant: 'danger',
      size: 'md',
      disabled: true,
      onclick,
      children: textSnippet('Uninstall')
    });
    expect(btn).toHaveAttribute('data-variant', 'danger');
    expect(btn).toHaveAttribute('data-size', 'md');
    expect(btn).toBeDisabled();
    await fireEvent.click(btn);
    expect(onclick).toHaveBeenCalledTimes(1);
  });
});

describe('Badge', () => {
  it('renders tone metadata and text content', () => {
    const { getByText } = render(Badge, {
      tone: 'warning',
      children: textSnippet('Update available')
    });
    const el = getByText('Update available').closest('[data-tone]');
    expect(el).toHaveAttribute('data-tone', 'warning');
  });
});

describe('Tooltip', () => {
  it('shows tooltip text on focus', async () => {
    const { getByRole, findByRole } = render(Tooltip, {
      text: 'Open folder',
      children: createRawSnippet(() => ({
        render: () => `<button type="button">Folder</button>`
      }))
    });
    const trigger = getByRole('button', { name: 'Folder' });
    await fireEvent.focusIn(trigger);
    const tip = await findByRole('tooltip');
    expect(tip).toHaveTextContent('Open folder');
  });
});

describe('Input', () => {
  it('renders placeholder and accepts user input', async () => {
    const { getByPlaceholderText } = render(Input, {
      value: '',
      placeholder: 'Search mods...'
    });
    const input = getByPlaceholderText('Search mods...') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: 'BepInEx' } });
    expect(input.value).toBe('BepInEx');
  });
});
