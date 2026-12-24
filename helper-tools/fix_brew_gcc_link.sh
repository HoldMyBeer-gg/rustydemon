#!/bin/sh
# This is to reinstall gcc after a SteamOS update
set -e

sudo steamos-readonly disable
sudo pacman-key --init
sudo pacman-key --populate archlinux holo
sudo pacman -Sy --noconfirm gcc
sudo steamos-readonly enable
