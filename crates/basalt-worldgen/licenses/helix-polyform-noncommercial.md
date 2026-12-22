Required Notice: Copyright (c) 2026 The Helix Authors (https://github.com/helix-bedrock)
Required Notice: This software comes with the extra permissions in ADDITIONAL-PERMISSIONS.md and the notices in NOTICE.md, which are part of these terms.

# PolyForm Noncommercial License 1.0.0

<https://polyformproject.org/licenses/noncommercial/1.0.0>

## Acceptance

In order to get any license under these terms, you must agree to them as both strict obligations and conditions to all your licenses.

## Copyright License

The licensor grants you a copyright license for the software to do everything you might do with the software that would otherwise infringe the licensor's copyright in it for any permitted purpose.  However, you may only distribute the software according to [Distribution License](#distribution-license) and make changes or new works based on the software according to [Changes and New Works License](#changes-and-new-works-license).

## Distribution License

The licensor grants you an additional copyright license to distribute copies of the software.  Your license to distribute covers distributing the software with changes and new works permitted by [Changes and New Works License](#changes-and-new-works-license).

## Notices

You must ensure that anyone who gets a copy of any part of the software from you also gets a copy of these terms or the URL for them above, as well as copies of any plain-text lines beginning with `Required Notice:` that the licensor provided with the software.  For example:

> Required Notice: Copyright Yoyodyne, Inc. (http://example.com)

## Changes and New Works License

The licensor grants you an additional copyright license to make changes and new works based on the software for any permitted purpose.

## Patent License

The licensor grants you a patent license for the software that covers patent claims the licensor can license, or becomes able to license, that you would infringe by using the software.

## Noncommercial Purposes

Any noncommercial purpose is a permitted purpose.

## Personal Uses

Personal use for research, experiment, and testing for the benefit of public knowledge, personal study, private entertainment, hobby projects, amateur pursuits, or religious observance, without any anticipated commercial application, is use for a permitted purpose.

## Noncommercial Organizations

Use by any charitable organization, educational institution, public research organization, public safety or health organization, environmental protection organization, or government institution is use for a permitted purpose regardless of the source of funding or obligations resulting from the funding.

## Fair Use

You may have "fair use" rights for the software under the law. These terms do not limit them.

## No Other Rights

These terms do not allow you to sublicense or transfer any of your licenses to anyone else, or prevent the licensor from granting licenses to anyone else.  These terms do not imply any other licenses.

## Patent Defense

If you make any written claim that the software infringes or contributes to infringement of any patent, your patent license for the software granted under these terms ends immediately. If your company makes such a claim, your patent license ends immediately for work on behalf of your company.

## Violations

The first time you are notified in writing that you have violated any of these terms, or done anything with the software not covered by your licenses, your licenses can nonetheless continue if you come into full compliance with these terms, and take practical steps to correct past violations, within 32 days of receiving notice.  Otherwise, all your licenses end immediately.

## No Liability

***As far as the law allows, the software comes as is, without any warranty or condition, and the licensor will not be liable to you for any damages arising out of these terms or the use or nature of the software, under any kind of legal claim.***

## Definitions

The **licensor** is the individual or entity offering these terms, and the **software** is the software the licensor makes available under these terms.

**You** refers to the individual or entity agreeing to these terms.

**Your company** is any legal entity, sole proprietorship, or other kind of organization that you work for, plus all organizations that have control over, are under the control of, or are under common control with that organization.  **Control** means ownership of substantially all the assets of an entity, or the power to direct its management and policies by vote, contract, or otherwise.  Control can be direct or indirect.

**Your licenses** are all the licenses granted to you for the software under these terms.

**Use** means anything you do with the software requiring one of your licenses.


# Helix Additional Permissions

These permissions are added to the PolyForm Noncommercial License 1.0.0 that
covers this software (see `LICENSE`). The licensor gives them on top of that
license. Where this file and the license disagree, this file wins, but only
for the permissions it lists. It never takes a right away.

## 1. Running servers

You may run the software, changed or unchanged, to operate a Minecraft:
Bedrock Edition server, even if the server makes money. For example, a server
may take donations or sell ranks, subscriptions or in-game items, as long as
it follows Mojang's Minecraft Usage Guidelines. Running a server counts as a
permitted purpose, even for a company.

## 2. Plugins

A plugin is a program that works with the software only through its public
API (its exported Go packages, its plugin interfaces, and the scripting API
once there is one), and that does not include the software's own source code
beyond what is needed to call that API.

A plugin is your own work, not a "new work" made from the software. You may
license, sell and distribute your plugins under any terms you choose. This
license applies to a plugin only where the plugin copies the software's code.

## 3. What stays forbidden

Except as permitted above, you may not, for money or anything else of value:

- sell, rent or license the software, any part of its code, or any version
  of it, changed or unchanged;
- include the software or its code in a product you sell;
- charge for access to the software's source code;
- sell hosting whose main offer is running the software for other people.

Only add-ons, meaning plugins as defined in permission 2, may be sold. The
engine itself may never be sold, by anyone.

## 4. Third-party code

Some repos contain code taken from other projects under their own licenses,
such as MIT. That code stays under its original license, and its notices are
kept in `CREDITS.md` and `licenses/`. These permissions do not change it.


# Notice

## Minecraft and Mojang

Helix is not an official Minecraft product. It is not approved by or
associated with Mojang or Microsoft. "Minecraft" is a trademark of Mojang
Synergies AB.

The game behaviour in Helix's engine, world generation, entity and redstone
code was rebuilt in Go by studying Mojang's Bedrock Dedicated Server (BDS).
That includes reading its decompiled binary. The algorithms and the game
behaviour they produce come from Mojang's work, and Helix credits Mojang for
them. Helix's Go code was written by the Helix authors. No Mojang source or
binary code is included.

Because of this, Helix is licensed for noncommercial use only (see `LICENSE`
and `ADDITIONAL-PERMISSIONS.md`). Nobody, including the Helix authors, may
sell Helix or its code.

Anyone who runs Helix must follow Mojang's Minecraft End User License
Agreement and Minecraft Usage Guidelines:
<https://www.minecraft.net/eula> and
<https://www.minecraft.net/usage-guidelines>.

## Mojang data

Some repos ship game data that came from Mojang: block states, items, recipes,
worldgen settings and similar files, taken from BDS, Mojang's
`bedrock-samples`, or Minecraft: Java Edition. That data belongs to Mojang.
The Helix license does not cover it.

## Third-party code

Code taken from other projects, with its source, commit and license, is listed
in each repo's `CREDITS.md`, and the original license texts are in `licenses/`.
